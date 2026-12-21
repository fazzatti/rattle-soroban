#![no_std]
use soroban_sdk::{
    assert_with_error, contract, contracterror, contractevent, contractimpl, contracttype,
    symbol_short, Address, Env, Symbol,
};

// A small identity verifier and compliance module. All limits are in
// seven-decimal units. Keep personal documents and names off the ledger.
#[contracttype]
#[derive(Clone)]
pub struct AccountSnapshot {
    pub address: Address,
    pub balance: i128,
    pub frozen: i128,
}

#[contracttype]
#[derive(Clone, Eq, PartialEq)]
pub enum TransferKind {
    Standard,
    Delegated(Address),
    Forced,
    Recovery,
}

const ADMIN: Symbol = symbol_short!("Admin");
const ISSUER: Symbol = symbol_short!("Issuer");
const TOKEN: Symbol = symbol_short!("Token");
const ISSUED: Symbol = symbol_short!("Issued");

#[contracttype]
enum DataKey {
    ValidUntil(Address),
    Country(Address),
    Permitted(u32),
    Sent((Address, u64)),
    Recovery(Address),
    RecoveryUntil(Address),
}

const SUPPLY_CAP: i128 = 1000000000000;
const HOLDING_CAP: i128 = 10000000000;
const DAILY_CAP: i128 = 5000000000;

#[contracterror]
enum PolicyError {
    Bound = 1,
    UnknownToken = 2,
    Expired = 3,
    Country = 4,
    InvalidAmount = 5,
    HoldingLimit = 6,
    SupplyLimit = 7,
    DailyLimit = 8,
    WrongRecoveryTarget = 9,
}

#[contractevent(data_format = "vec")]
struct Eligibility {
    #[topic]
    account: Address,
    country: u32,
    until: u64,
}

#[contractevent(topics = ["recovery"], data_format = "single-value")]
struct RecoveryApproved {
    #[topic]
    account: Address,
    #[topic]
    target: Address,
    until: u64,
}

#[contractevent(topics = ["cancel"], data_format = "vec")]
struct RecoveryCancelled {
    #[topic]
    account: Address,
}

#[contract]
pub struct TransferPolicy;

#[contractimpl]
impl TransferPolicy {
    pub fn __constructor(env: Env, admin: Address, issuer: Address) {
        let instance = env.storage().instance();
        instance.set(&ADMIN, &admin);
        instance.set(&ISSUER, &issuer);
        instance.set(&ISSUED, &0i128);
        env.storage()
            .persistent()
            .set(&DataKey::Permitted(1), &true);
    }

    // The token can call the hooks only after its address is bound once.
    pub fn bind_token(env: Env, token: Address, operator: Address) {
        let instance = env.storage().instance();
        instance.get::<_, Address>(&ADMIN).unwrap().require_auth();
        assert_with_error!(
            &env,
            operator == instance.get(&ADMIN).unwrap() && !instance.has(&TOKEN),
            PolicyError::Bound
        );
        instance.set(&TOKEN, &token);
    }

    pub fn set_country(env: Env, country: u32, allowed: bool) {
        env.storage()
            .instance()
            .get::<_, Address>(&ADMIN)
            .unwrap()
            .require_auth();
        env.storage()
            .persistent()
            .set(&DataKey::Permitted(country), &allowed);
    }

    // Zero revokes a grant. Expiry is an exclusive Unix timestamp.
    pub fn set_eligibility(env: Env, account: Address, country: u32, until: u64) {
        let persistent = env.storage().persistent();
        env.storage()
            .instance()
            .get::<_, Address>(&ISSUER)
            .unwrap()
            .require_auth();
        assert_with_error!(
            &env,
            until == 0 || until > env.ledger().timestamp(),
            PolicyError::Expired
        );
        persistent.set(&DataKey::Country(account.clone()), &country);
        persistent.set(&DataKey::ValidUntil(account.clone()), &until);
        Eligibility {
            account,
            country,
            until,
        }
        .publish(&env);
    }

    pub fn is_eligible(env: Env, account: Address) -> bool {
        let persistent = env.storage().persistent();
        persistent
            .get(&DataKey::ValidUntil(account.clone()))
            .unwrap_or(0)
            > env.ledger().timestamp()
            && persistent
                .get(&DataKey::Permitted(
                    persistent
                        .get(&DataKey::Country(account.clone()))
                        .unwrap_or(0),
                ))
                .unwrap_or(false)
    }

    pub fn verify_identity(env: Env, account: Address) {
        let persistent = env.storage().persistent();
        assert_with_error!(
            &env,
            persistent
                .get(&DataKey::ValidUntil(account.clone()))
                .unwrap_or(0)
                > env.ledger().timestamp(),
            PolicyError::Expired
        );
        assert_with_error!(
            &env,
            persistent
                .get(&DataKey::Permitted(
                    persistent
                        .get(&DataKey::Country(account.clone()))
                        .unwrap_or(0)
                ))
                .unwrap_or(false),
            PolicyError::Country
        );
    }

    // A manager can carry out a recovery only after the administrator
    // has independently designated the replacement account.
    pub fn approve_recovery(env: Env, account: Address, target: Address, until: u64) {
        let persistent = env.storage().persistent();
        env.storage()
            .instance()
            .get::<_, Address>(&ADMIN)
            .unwrap()
            .require_auth();
        assert_with_error!(&env, account != target, PolicyError::WrongRecoveryTarget);
        Self::verify_identity(env.clone(), target.clone());
        assert_with_error!(
            &env,
            until > env.ledger().timestamp()
                && until
                    <= persistent
                        .get(&DataKey::ValidUntil(target.clone()))
                        .unwrap(),
            PolicyError::Expired
        );
        persistent.set(&DataKey::Recovery(account.clone()), &target);
        persistent.set(&DataKey::RecoveryUntil(account.clone()), &until);
        RecoveryApproved {
            account,
            target,
            until,
        }
        .publish(&env);
    }

    pub fn cancel_recovery(env: Env, account: Address) {
        let persistent = env.storage().persistent();
        env.storage()
            .instance()
            .get::<_, Address>(&ADMIN)
            .unwrap()
            .require_auth();
        persistent.remove(&DataKey::Recovery(account.clone()));
        persistent.remove(&DataKey::RecoveryUntil(account.clone()));
        RecoveryCancelled { account }.publish(&env);
    }

    pub fn recovery_target(env: Env, account: Address) -> Option<Address> {
        let persistent = env.storage().persistent();
        if persistent.has(&DataKey::Recovery(account.clone()))
            && env.ledger().timestamp()
                < persistent
                    .get(&DataKey::RecoveryUntil(account.clone()))
                    .unwrap_or(0)
        {
            Some(persistent.get(&DataKey::Recovery(account.clone())).unwrap())
        } else {
            None
        }
    }

    fn authorize(env: &Env, token: Address) {
        assert_with_error!(
            env,
            env.storage().instance().get::<_, Address>(&TOKEN).unwrap() == token,
            PolicyError::UnknownToken
        );
        token.require_auth();
    }

    pub fn created(env: Env, to: AccountSnapshot, amount: i128, token: Address) {
        let instance = env.storage().instance();
        Self::authorize(&env, token);
        assert_with_error!(&env, amount > 0, PolicyError::InvalidAmount);
        assert_with_error!(
            &env,
            to.balance + amount <= HOLDING_CAP,
            PolicyError::HoldingLimit
        );
        let supply = instance.get::<_, i128>(&ISSUED).unwrap() + amount;
        assert_with_error!(&env, supply <= SUPPLY_CAP, PolicyError::SupplyLimit);
        instance.set(&ISSUED, &supply);
    }

    pub fn destroyed(env: Env, from: AccountSnapshot, amount: i128, token: Address) {
        let instance = env.storage().instance();
        Self::authorize(&env, token);
        assert_with_error!(
            &env,
            amount > 0 && amount <= from.balance,
            PolicyError::InvalidAmount
        );
        assert_with_error!(
            &env,
            amount <= instance.get::<_, i128>(&ISSUED).unwrap(),
            PolicyError::SupplyLimit
        );
        instance.set(
            &ISSUED,
            &(instance.get::<_, i128>(&ISSUED).unwrap() - amount),
        );
    }

    pub fn transferred(
        env: Env,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
        token: Address,
    ) {
        let persistent = env.storage().persistent();
        Self::authorize(&env, token);
        assert_with_error!(
            &env,
            amount > 0 && amount <= from.balance,
            PolicyError::InvalidAmount
        );
        assert_with_error!(
            &env,
            to.balance + amount <= HOLDING_CAP,
            PolicyError::HoldingLimit
        );
        let day = env.ledger().timestamp() / 86400;
        let key = (from.address.clone(), day);
        if kind == TransferKind::Recovery {
            let target = Self::recovery_target(env.clone(), from.address.clone());
            assert_with_error!(
                &env,
                from.address != to.address && target.is_some() && target.unwrap() == to.address,
                PolicyError::WrongRecoveryTarget
            );
            // Recovering a balance moves the daily usage, even for a balance
            // greater than the spending cap. It never refreshes the allowance.
            let next_key = (to.address, day);
            let previous = persistent
                .get::<_, i128>(&DataKey::Sent(key.clone()))
                .unwrap_or(0);
            assert_with_error!(&env, previous <= DAILY_CAP, PolicyError::DailyLimit);
            let carried = (previous
                + persistent
                    .get(&DataKey::Sent(next_key.clone()))
                    .unwrap_or(0)
                    .max(0))
            .min(DAILY_CAP);
            persistent.set(&DataKey::Sent(next_key), &carried);
            persistent.remove(&DataKey::Sent(key));
            persistent.remove(&DataKey::Recovery(from.address.clone()));
            persistent.remove(&DataKey::RecoveryUntil(from.address.clone()));
        } else {
            let next = persistent.get(&DataKey::Sent(key.clone())).unwrap_or(0) + amount;
            assert_with_error!(&env, next <= DAILY_CAP, PolicyError::DailyLimit);
            persistent.set(&DataKey::Sent(key), &next);
        }
    }
}
