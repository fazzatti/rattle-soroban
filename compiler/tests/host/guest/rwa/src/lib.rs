#![no_std]
use soroban_sdk::{
    assert_with_error, contract, contractclient, contracterror, contractevent, contractimpl,
    contracttype, symbol_short, vec, Address, Env, MuxedAddress, String, Symbol, Vec,
};

// Participation units for a Testnet exercise. An external verifier checks
// eligibility. Compliance receives pre-operation snapshots after each update.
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

#[contractclient(name = "IdentityClient")]
pub trait Identity {
    fn verify_identity(env: Env, account: Address);
    fn recovery_target(env: Env, account: Address) -> Option<Address>;
}

#[contractclient(name = "PolicyClient")]
pub trait Policy {
    fn created(env: Env, to: AccountSnapshot, amount: i128, token: Address);
    fn destroyed(env: Env, from: AccountSnapshot, amount: i128, token: Address);
    fn transferred(
        env: Env,
        from: AccountSnapshot,
        to: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
        token: Address,
    );
}

// Renew for 518,400 ledgers when the remaining lifetime reaches 501,120.
const TOKEN_TTL_THRESHOLD: u32 = 501_120;
const TOKEN_TTL: u32 = 518_400;
// Membership uses OpenZeppelin's longer lifetime of 1,555,200 ledgers.
const ROLE_TTL_THRESHOLD: u32 = 1_537_920;
const ROLE_TTL: u32 = 1_555_200;

const NAME: Symbol = symbol_short!("Name");
const TICKER: Symbol = symbol_short!("Ticker");
const ADMIN: Symbol = symbol_short!("Admin");
const CANDIDATE: Symbol = symbol_short!("Candidate");
const DEADLINE: Symbol = symbol_short!("Deadline");
// Keep Candidate and Deadline readable by older deployments. This marker
// follows the lifetime of a Soroban temporary role offer.
const OFFER: Symbol = symbol_short!("Offer");
const ROLES: Symbol = symbol_short!("Roles");
const ISSUER_ID: Symbol = symbol_short!("IssuerID");
const VERIFIER: Symbol = symbol_short!("Verifier");
const PAUSED: Symbol = symbol_short!("Paused");
const SUPPLY: Symbol = symbol_short!("Supply");

#[contracttype]
enum DataKey {
    Members(Symbol),
    RoleAdmin(Symbol),
    Frozen(Address),
    Locked(Address),
    Retired(Address),
    Balance(Address),
    Limit((Address, Address)),
    Expiry((Address, Address)),
}

#[contracterror]
enum RoleTransferError {
    NoPendingTransfer = 2200,
    InvalidLiveUntilLedger = 2201,
    InvalidPendingAccount = 2202,
    TransferExpired = 2203,
}

#[contractevent(topics = ["role_granted"], data_format = "map")]
struct RoleGranted {
    #[topic]
    role: Symbol,
    #[topic]
    account: Address,
    caller: Address,
}

#[contractevent(topics = ["role_revoked"], data_format = "map")]
struct RoleRevoked {
    #[topic]
    role: Symbol,
    #[topic]
    account: Address,
    caller: Address,
}

#[contractevent(topics = ["admin_renounced"], data_format = "map")]
struct AdminRenounced {
    #[topic]
    admin: Address,
}

#[contractevent(topics = ["role_admin_changed"], data_format = "map")]
struct RoleAdminChanged {
    #[topic]
    role: Symbol,
    previous_admin_role: Symbol,
    new_admin_role: Symbol,
}

#[contracterror]
enum AccessControlError {
    Unauthorized = 2000,
    AdminNotSet = 2001,
    IndexOutOfBounds = 2002,
    AdminRoleNotFound = 2003,
    RoleCountIsNotZero = 2004,
    RoleNotFound = 2005,
    AdminAlreadySet = 2006,
    RoleNotHeld = 2007,
    RoleIsEmpty = 2008,
    TransferInProgress = 2009,
    MaxRolesExceeded = 2010,
}

#[contractevent(topics = ["admin_transfer_completed"], data_format = "map")]
struct AdminTransferCompleted {
    #[topic]
    new_admin: Address,
    previous_admin: Address,
}

#[contractevent(topics = ["admin_transfer_initiated"], data_format = "map")]
struct AdminTransferInitiated {
    #[topic]
    current_admin: Address,
    new_admin: Address,
    live_until_ledger: u32,
}

#[contractevent(topics = ["paused"], data_format = "map")]
struct Paused {}

#[contractevent(topics = ["unpaused"], data_format = "map")]
struct Unpaused {}

#[contracterror]
enum PausableError {
    EnforcedPause = 1000,
    ExpectedPause = 1001,
}

#[contractevent(topics = ["burn"], data_format = "map")]
struct Burn {
    #[topic]
    from: Address,
    amount: i128,
}

#[contractevent(topics = ["mint"], data_format = "map")]
struct Mint {
    #[topic]
    to: Address,
    amount: i128,
}

#[contracterror]
enum RWAError {
    InsufficientBalance = 300,
    LessThanZero = 301,
    AddressFrozen = 302,
    InsufficientFreeTokens = 303,
    IdentityVerificationFailed = 304,
    ComplianceNotSet = 307,
    OnchainIdNotSet = 308,
    VersionNotSet = 309,
    ClaimTopicsAndIssuersNotSet = 310,
    IdentityRegistryStorageNotSet = 311,
    IdentityVerifierNotSet = 312,
    IdentityMismatch = 313,
    BatchSizeMismatch = 314,
}

#[contractevent(topics = ["tokens_frozen"], data_format = "map")]
struct TokensFrozen {
    #[topic]
    user_address: Address,
    amount: i128,
}

#[contractevent(topics = ["address_frozen"], data_format = "map")]
struct AddressFrozen {
    #[topic]
    user_address: Address,
    #[topic]
    is_frozen: bool,
}

#[contractevent(topics = ["compliance_set"], data_format = "map")]
struct ComplianceSet {
    #[topic]
    compliance: Address,
}

#[contractevent(topics = ["tokens_unfrozen"], data_format = "map")]
struct TokensUnfrozen {
    #[topic]
    user_address: Address,
    amount: i128,
}

#[contractevent(topics = ["recovery_success"], data_format = "map")]
struct RecoverySuccess {
    #[topic]
    old_account: Address,
    #[topic]
    new_account: Address,
}

#[contractevent(topics = ["identity_verifier_set"], data_format = "map")]
struct IdentityVerifierSet {
    #[topic]
    identity_verifier: Address,
}

#[contractevent(topics = ["approve"], data_format = "map")]
struct Approve {
    #[topic]
    owner: Address,
    #[topic]
    spender: Address,
    amount: i128,
    live_until_ledger: u32,
}

#[contractevent(topics = ["transfer"], data_format = "single-value")]
struct Transfer {
    #[topic]
    from: Address,
    #[topic]
    to: Address,
    amount: i128,
}

#[contractevent(topics = ["transfer"], data_format = "map")]
struct MuxedTransfer {
    #[topic]
    from: Address,
    #[topic]
    to: Address,
    to_muxed_id: Option<u64>,
    amount: i128,
}

#[contracterror]
enum FungibleTokenError {
    InsufficientBalance = 100,
    InsufficientAllowance = 101,
    InvalidLiveUntilLedger = 102,
    LessThanZero = 103,
    MathOverflow = 104,
    UnsetMetadata = 105,
    ExceededCap = 106,
    InvalidCap = 107,
    CapNotSet = 108,
    SACNotSet = 109,
    SACAddressMismatch = 110,
    SACMissingFnParam = 111,
    SACInvalidFnParam = 112,
    UserNotAllowed = 113,
    UserBlocked = 114,
}

#[contract]
pub struct ParticipationToken;

#[contractimpl]
impl ParticipationToken {
    pub fn __constructor(
        env: Env,
        name: String,
        symbol: String,
        admin: Address,
        manager: Address,
        compliance: Address,
        identity_verifier: Address,
    ) {
        let instance = env.storage().instance();
        let role = symbol_short!("manager");
        instance.set(&NAME, &name);
        instance.set(&TICKER, &symbol);
        instance.set(&ADMIN, &admin);
        instance.set(&ROLES, &vec![&env, role.clone()]);
        env.storage().persistent().set(
            &DataKey::Members(role.clone()),
            &vec![&env, manager.clone()],
        );
        instance.set(&VERIFIER, &identity_verifier);
        instance.set(&Symbol::new(&env, "Compliance"), &compliance);
        instance.set(&SUPPLY, &0i128);
        instance.set(&PAUSED, &false);
        RoleGranted {
            role,
            account: manager,
            caller: admin,
        }
        .publish(&env);
        ComplianceSet { compliance }.publish(&env);
        IdentityVerifierSet { identity_verifier }.publish(&env);
    }

    // Roles are enumerable. The admin can delegate control of a role to
    // another role. A pending transfer never changes the current admin.

    fn members(env: &Env, role: Symbol) -> Vec<Address> {
        env.storage()
            .persistent()
            .get(&DataKey::Members(role.clone()))
            .unwrap_or(vec![env])
    }

    fn manager(env: &Env, account: Address) -> bool {
        Self::members(env, symbol_short!("manager")).contains(account)
    }

    fn check_manager(env: &Env, operator: Address) {
        assert_with_error!(
            env,
            Self::manager(env, operator.clone()),
            AccessControlError::Unauthorized
        );
        operator.require_auth();
    }

    fn admin(env: &Env) -> Address {
        let current = Self::get_admin(env.clone());
        assert_with_error!(env, current.is_some(), AccessControlError::AdminNotSet);
        current.unwrap()
    }

    pub fn get_admin(env: Env) -> Option<Address> {
        let instance = env.storage().instance();
        if instance.has(&ADMIN) {
            Some(instance.get(&ADMIN).unwrap())
        } else {
            None
        }
    }

    fn has_offer(env: &Env) -> bool {
        let state = env.storage().instance();
        state.has(&CANDIDATE)
            && (env.ledger().sequence() <= state.get::<_, u32>(&DEADLINE).unwrap()
                || env.storage().temporary().has(&OFFER))
    }

    pub fn transfer_admin_role(env: Env, new_admin: Address, live_until_ledger: u32) {
        let instance = env.storage().instance();
        let current_admin = Self::admin(&env);
        current_admin.require_auth();
        if live_until_ledger == 0 {
            assert_with_error!(
                &env,
                Self::has_offer(&env),
                RoleTransferError::NoPendingTransfer
            );
            assert_with_error!(
                &env,
                instance.get::<_, Address>(&CANDIDATE).unwrap() == new_admin,
                RoleTransferError::InvalidPendingAccount
            );
            instance.remove(&CANDIDATE);
            instance.remove(&DEADLINE);
            env.storage().temporary().remove(&OFFER);
        } else {
            assert_with_error!(
                &env,
                live_until_ledger >= env.ledger().sequence()
                    && live_until_ledger <= env.ledger().max_live_until_ledger(),
                RoleTransferError::InvalidLiveUntilLedger
            );
            instance.set(&CANDIDATE, &new_admin);
            instance.set(&DEADLINE, &live_until_ledger);
            let remaining = live_until_ledger - env.ledger().sequence();
            let temporary = env.storage().temporary();
            temporary.set(&OFFER, &true);
            temporary.extend_ttl(&OFFER, remaining, remaining);
        }
        AdminTransferInitiated {
            current_admin,
            new_admin,
            live_until_ledger,
        }
        .publish(&env);
    }

    pub fn accept_admin_transfer(env: Env) {
        let instance = env.storage().instance();
        let previous_admin = Self::admin(&env);
        assert_with_error!(
            &env,
            Self::has_offer(&env),
            RoleTransferError::NoPendingTransfer
        );
        let new_admin: Address = instance.get(&CANDIDATE).unwrap();
        assert_with_error!(
            &env,
            env.ledger().sequence() <= instance.get(&DEADLINE).unwrap(),
            RoleTransferError::TransferExpired
        );
        new_admin.require_auth();
        instance.set(&ADMIN, &new_admin);
        instance.remove(&CANDIDATE);
        instance.remove(&DEADLINE);
        env.storage().temporary().remove(&OFFER);
        AdminTransferCompleted {
            new_admin,
            previous_admin,
        }
        .publish(&env);
    }

    pub fn renounce_admin(env: Env) {
        let instance = env.storage().instance();
        let admin = Self::admin(&env);
        admin.require_auth();
        assert_with_error!(
            &env,
            !instance.has(&CANDIDATE)
                || env.ledger().sequence() > instance.get::<_, u32>(&DEADLINE).unwrap(),
            AccessControlError::TransferInProgress
        );
        instance.remove(&ADMIN);
        instance.remove(&CANDIDATE);
        instance.remove(&DEADLINE);
        env.storage().temporary().remove(&OFFER);
        AdminRenounced { admin }.publish(&env);
    }

    fn active_members(env: &Env, role: Symbol) -> Vec<Address> {
        let persistent = env.storage().persistent();
        let key = DataKey::Members(role.clone());
        if persistent.has(&key) {
            persistent.extend_ttl(&key, ROLE_TTL_THRESHOLD, ROLE_TTL);
        }
        Self::members(env, role)
    }

    pub fn has_role(env: Env, account: Address, role: Symbol) -> Option<u32> {
        Self::active_members(&env, role).first_index_of(account)
    }

    pub fn get_role_member_count(env: Env, role: Symbol) -> u32 {
        Self::active_members(&env, role).len()
    }

    pub fn get_role_member(env: Env, role: Symbol, index: u32) -> Address {
        let members = Self::active_members(&env, role);
        assert_with_error!(
            &env,
            index < members.len(),
            AccessControlError::IndexOutOfBounds
        );
        members.get_unchecked(index)
    }

    pub fn get_existing_roles(env: Env) -> Vec<Symbol> {
        env.storage().instance().get(&ROLES).unwrap()
    }

    pub fn get_role_admin(env: Env, role: Symbol) -> Option<Symbol> {
        let persistent = env.storage().persistent();
        if persistent.has(&DataKey::RoleAdmin(role.clone())) {
            persistent.extend_ttl(
                &DataKey::RoleAdmin(role.clone()),
                ROLE_TTL_THRESHOLD,
                ROLE_TTL,
            );
            Some(
                persistent
                    .get::<_, Symbol>(&DataKey::RoleAdmin(role.clone()))
                    .unwrap(),
            )
        } else {
            None
        }
    }

    pub fn set_role_admin(env: Env, role: Symbol, admin_role: Symbol) {
        Self::admin(&env).require_auth();
        let key = DataKey::RoleAdmin(role.clone());
        let persistent = env.storage().persistent();
        let previous_admin_role = persistent.get(&key).unwrap_or(Symbol::new(&env, ""));
        persistent.set(&key, &admin_role);
        RoleAdminChanged {
            role,
            previous_admin_role,
            new_admin_role: admin_role,
        }
        .publish(&env);
    }

    fn check_role_admin(env: &Env, role: Symbol, caller: Address) {
        caller.require_auth();
        let admin = Self::get_admin(env.clone());
        if admin.is_none() || admin.unwrap() != caller {
            let required = Self::get_role_admin(env.clone(), role);
            assert_with_error!(
                env,
                required.is_some() && Self::members(env, required.unwrap()).contains(caller),
                AccessControlError::Unauthorized
            );
        }
    }

    pub fn grant_role(env: Env, account: Address, role: Symbol, caller: Address) {
        Self::check_role_admin(&env, role.clone(), caller.clone());
        let mut group = Self::members(&env, role.clone());
        if group.contains(account.clone()) {
            return;
        }
        if group.is_empty() {
            let instance = env.storage().instance();
            let mut roles: Vec<Symbol> = instance.get(&ROLES).unwrap();
            assert_with_error!(
                &env,
                roles.len() < 256,
                AccessControlError::MaxRolesExceeded
            );
            roles.push_back(role.clone());
            instance.set(&ROLES, &roles);
        }
        group.push_back(account.clone());
        env.storage()
            .persistent()
            .set(&DataKey::Members(role.clone()), &group);
        RoleGranted {
            role,
            account,
            caller,
        }
        .publish(&env);
    }

    fn remove_member(env: &Env, account: Address, role: Symbol, caller: Address) {
        let instance = env.storage().instance();
        let mut group = Self::members(env, role.clone());
        let index = group.first_index_of(account.clone());
        assert_with_error!(env, index.is_some(), AccessControlError::RoleNotHeld);
        let last = group.pop_back_unchecked();
        if index.unwrap() < group.len() {
            group.set(index.unwrap(), last);
        }
        env.storage()
            .persistent()
            .set(&DataKey::Members(role.clone()), &group);
        if group.is_empty() {
            let mut roles: Vec<Symbol> = instance.get(&ROLES).unwrap();
            roles.remove_unchecked(roles.first_index_of(role.clone()).unwrap());
            instance.set(&ROLES, &roles);
        }
        RoleRevoked {
            role,
            account,
            caller,
        }
        .publish(env);
    }

    pub fn revoke_role(env: Env, account: Address, role: Symbol, caller: Address) {
        Self::check_role_admin(&env, role.clone(), caller.clone());
        Self::remove_member(&env, account, role, caller);
    }

    pub fn renounce_role(env: Env, role: Symbol, caller: Address) {
        caller.require_auth();
        Self::remove_member(&env, caller.clone(), role, caller);
    }

    // Configuration and reporting
    pub fn name(env: Env) -> String {
        env.storage().instance().get(&NAME).unwrap()
    }

    pub fn symbol(env: Env) -> String {
        env.storage().instance().get(&TICKER).unwrap()
    }

    pub fn decimals(_env: Env) -> u32 {
        7
    }

    pub fn version(env: Env) -> String {
        // Earlier deployments initialized IssuerID and exposed version "1".
        assert_with_error!(
            &env,
            env.storage().instance().has(&ISSUER_ID),
            RWAError::VersionNotSet
        );
        String::from_str(&env, "1")
    }

    pub fn onchain_id(env: Env) -> Address {
        let value: Option<Address> = env.storage().instance().get(&ISSUER_ID);
        assert_with_error!(&env, value.is_some(), RWAError::OnchainIdNotSet);
        value.unwrap()
    }

    pub fn compliance(env: Env) -> Address {
        env.storage()
            .instance()
            .get(&Symbol::new(&env, "Compliance"))
            .unwrap()
    }

    pub fn identity_verifier(env: Env) -> Address {
        env.storage().instance().get(&VERIFIER).unwrap()
    }

    pub fn set_compliance(env: Env, compliance: Address, operator: Address) {
        Self::check_manager(&env, operator);
        env.storage()
            .instance()
            .set(&Symbol::new(&env, "Compliance"), &compliance);
        ComplianceSet { compliance }.publish(&env);
    }

    pub fn set_identity_verifier(env: Env, identity_verifier: Address, operator: Address) {
        Self::check_manager(&env, operator);
        env.storage().instance().set(&VERIFIER, &identity_verifier);
        IdentityVerifierSet { identity_verifier }.publish(&env);
    }

    pub fn paused(env: Env) -> bool {
        env.storage().instance().get(&PAUSED).unwrap()
    }

    pub fn pause(env: Env, caller: Address) {
        // The SDK's only_admin gate checks the stored administrator.
        let _caller = caller;
        Self::admin(&env).require_auth();
        let instance = env.storage().instance();
        assert_with_error!(
            &env,
            !instance.get::<_, bool>(&PAUSED).unwrap(),
            PausableError::EnforcedPause
        );
        instance.set(&PAUSED, &true);
        Paused {}.publish(&env);
    }

    pub fn unpause(env: Env, caller: Address) {
        // The SDK's only_admin gate checks the stored administrator.
        let _caller = caller;
        Self::admin(&env).require_auth();
        let instance = env.storage().instance();
        assert_with_error!(
            &env,
            instance.get::<_, bool>(&PAUSED).unwrap(),
            PausableError::ExpectedPause
        );
        instance.set(&PAUSED, &false);
        Unpaused {}.publish(&env);
    }

    pub fn total_supply(env: Env) -> i128 {
        env.storage().instance().get(&SUPPLY).unwrap()
    }

    pub fn balance(env: Env, account: Address) -> i128 {
        let persistent = env.storage().persistent();
        let key = DataKey::Balance(account.clone());
        if let Some(value) = persistent.get::<_, i128>(&key) {
            persistent.extend_ttl(&key, TOKEN_TTL_THRESHOLD, TOKEN_TTL);
            value
        } else {
            0
        }
    }

    pub fn is_frozen(env: Env, user_address: Address) -> bool {
        let persistent = env.storage().persistent();
        let key = DataKey::Frozen(user_address.clone());
        if let Some(value) = persistent.get::<_, bool>(&key) {
            persistent.extend_ttl(&key, TOKEN_TTL_THRESHOLD, TOKEN_TTL);
            value
        } else {
            false
        }
    }

    pub fn get_frozen_tokens(env: Env, user_address: Address) -> i128 {
        let persistent = env.storage().persistent();
        let key = DataKey::Locked(user_address.clone());
        if let Some(value) = persistent.get::<_, i128>(&key) {
            persistent.extend_ttl(&key, TOKEN_TTL_THRESHOLD, TOKEN_TTL);
            value
        } else {
            0
        }
    }

    fn snapshot(env: &Env, account: Address) -> AccountSnapshot {
        let persistent = env.storage().persistent();
        AccountSnapshot {
            address: account.clone(),
            balance: persistent
                .get(&DataKey::Balance(account.clone()))
                .unwrap_or(0),
            frozen: persistent
                .get(&DataKey::Locked(account.clone()))
                .unwrap_or(0),
        }
    }

    fn freeze_address(env: &Env, account: Address, frozen: bool) {
        // Respect permanent retirements recorded by older contracts.
        // New recoveries follow the OpenZeppelin freeze policy.
        assert_with_error!(
            env,
            !env.storage()
                .persistent()
                .get::<_, bool>(&DataKey::Retired(account.clone()))
                .unwrap_or(false),
            RWAError::AddressFrozen
        );
        env.storage()
            .persistent()
            .set(&DataKey::Frozen(account.clone()), &frozen);
        AddressFrozen {
            user_address: account,
            is_frozen: frozen,
        }
        .publish(env);
    }

    pub fn set_address_frozen(env: Env, user_address: Address, freeze: bool, operator: Address) {
        Self::check_manager(&env, operator);
        Self::freeze_address(&env, user_address, freeze);
    }

    fn adjust_lock(env: &Env, account: Address, amount: i128, freeze: bool) {
        assert_with_error!(env, amount >= 0, RWAError::LessThanZero);
        let current = Self::get_frozen_tokens(env.clone(), account.clone());
        let key = DataKey::Locked(account.clone());
        if freeze {
            let next = current + amount;
            assert_with_error!(
                env,
                next <= Self::balance(env.clone(), account.clone()),
                RWAError::InsufficientBalance
            );
            env.storage().persistent().set(&key, &next);
            TokensFrozen {
                user_address: account,
                amount,
            }
            .publish(env);
        } else {
            assert_with_error!(env, current >= amount, RWAError::InsufficientFreeTokens);
            env.storage().persistent().set(&key, &(current - amount));
            TokensUnfrozen {
                user_address: account,
                amount,
            }
            .publish(env);
        }
    }

    pub fn freeze_partial_tokens(env: Env, user_address: Address, amount: i128, operator: Address) {
        Self::check_manager(&env, operator);
        Self::adjust_lock(&env, user_address, amount, true);
    }

    pub fn unfreeze_partial_tokens(
        env: Env,
        user_address: Address,
        amount: i128,
        operator: Address,
    ) {
        Self::check_manager(&env, operator);
        Self::adjust_lock(&env, user_address, amount, false);
    }

    // Check eligibility before changing balances. A failing compliance hook
    // rolls back the local state, all nested calls and all application events.
    fn check_holder(env: &Env, account: Address) {
        assert_with_error!(
            env,
            !Self::paused(env.clone()),
            PausableError::EnforcedPause
        );
        assert_with_error!(
            env,
            !Self::is_frozen(env.clone(), account),
            RWAError::AddressFrozen
        );
    }

    fn debit(env: &Env, account: Address, amount: i128) {
        let balance = Self::balance(env.clone(), account.clone());
        assert_with_error!(env, amount >= 0, FungibleTokenError::LessThanZero);
        assert_with_error!(
            env,
            balance >= amount,
            FungibleTokenError::InsufficientBalance
        );
        env.storage()
            .persistent()
            .set(&DataKey::Balance(account), &(balance - amount));
    }

    fn credit(env: &Env, account: Address, amount: i128) {
        let balance = Self::balance(env.clone(), account.clone());
        assert_with_error!(
            env,
            balance <= i128::MAX - amount,
            FungibleTokenError::MathOverflow
        );
        env.storage()
            .persistent()
            .set(&DataKey::Balance(account), &(balance + amount));
    }

    // Manager burns, forced transfers and recovery can consume locked funds.
    // Report only the amount that had to be unlocked.
    fn release(env: &Env, before: AccountSnapshot, amount: i128) {
        assert_with_error!(env, before.balance >= amount, RWAError::InsufficientBalance);
        let free = before.balance - before.frozen;
        if amount > free {
            let unlocked = amount - free;
            env.storage().persistent().set(
                &DataKey::Locked(before.address.clone()),
                &(before.frozen - unlocked),
            );
            TokensUnfrozen {
                user_address: before.address,
                amount: unlocked,
            }
            .publish(env);
        }
    }

    fn verify_holder(env: &Env, account: Address) {
        IdentityClient::new(env, &Self::identity_verifier(env.clone())).verify_identity(&account);
    }

    fn issue(env: &Env, to: Address, amount: i128) {
        let instance = env.storage().instance();
        Self::check_holder(env, to.clone());
        Self::verify_holder(env, to.clone());
        let before = Self::snapshot(env, to.clone());
        let supply = Self::total_supply(env.clone());
        assert_with_error!(env, amount >= 0, FungibleTokenError::LessThanZero);
        assert_with_error!(
            env,
            supply <= i128::MAX - amount,
            FungibleTokenError::MathOverflow
        );
        instance.set(&SUPPLY, &(supply + amount));
        Self::credit(env, to.clone(), amount);
        PolicyClient::new(env, &Self::compliance(env.clone())).created(
            &before,
            &amount,
            &env.current_contract_address(),
        );
        Mint { to, amount }.publish(env);
    }

    pub fn mint(env: Env, to: Address, amount: i128, operator: Address) {
        Self::check_manager(&env, operator);
        Self::issue(&env, to, amount);
    }

    fn retire(env: &Env, account: Address, amount: i128) {
        let before = Self::snapshot(env, account.clone());
        Self::release(env, before.clone(), amount);
        Self::debit(env, account.clone(), amount);
        let supply = Self::total_supply(env.clone());
        assert_with_error!(env, supply >= amount, FungibleTokenError::MathOverflow);
        env.storage().instance().set(&SUPPLY, &(supply - amount));
        PolicyClient::new(env, &Self::compliance(env.clone())).destroyed(
            &before,
            &amount,
            &env.current_contract_address(),
        );
        Burn {
            from: account,
            amount,
        }
        .publish(env);
    }

    pub fn burn(env: Env, user_address: Address, amount: i128, operator: Address) {
        Self::check_manager(&env, operator);
        Self::retire(&env, user_address, amount);
    }

    fn move_units(
        env: &Env,
        sender: AccountSnapshot,
        receiver: AccountSnapshot,
        amount: i128,
        kind: TransferKind,
        to_muxed_id: Option<u64>,
    ) {
        Self::debit(env, sender.address.clone(), amount);
        Self::credit(env, receiver.address.clone(), amount);
        PolicyClient::new(env, &Self::compliance(env.clone())).transferred(
            &sender,
            &receiver,
            &amount,
            &kind,
            &env.current_contract_address(),
        );
        let from = sender.address;
        let to = receiver.address;
        if to_muxed_id.is_some() {
            MuxedTransfer {
                from,
                to,
                to_muxed_id,
                amount,
            }
            .publish(env);
        } else {
            Transfer { from, to, amount }.publish(env);
        }
    }

    fn validate_transfer(
        env: &Env,
        sender: AccountSnapshot,
        receiver: AccountSnapshot,
        amount: i128,
        check_sender: bool,
    ) {
        Self::check_holder(env, sender.address.clone());
        assert_with_error!(
            env,
            !Self::is_frozen(env.clone(), receiver.address.clone()),
            RWAError::AddressFrozen
        );
        assert_with_error!(
            env,
            amount <= sender.balance - sender.frozen,
            RWAError::InsufficientFreeTokens
        );
        if check_sender {
            Self::verify_holder(env, sender.address);
        }
        Self::verify_holder(env, receiver.address);
    }

    fn send(
        env: &Env,
        from: Address,
        to: Address,
        amount: i128,
        check_sender: bool,
        to_muxed_id: Option<u64>,
    ) {
        let sender = Self::snapshot(env, from.clone());
        let receiver = Self::snapshot(env, to.clone());
        Self::validate_transfer(env, sender.clone(), receiver.clone(), amount, check_sender);
        Self::move_units(
            env,
            sender,
            receiver,
            amount,
            TransferKind::Standard,
            to_muxed_id,
        );
    }

    pub fn transfer(env: Env, from: Address, to: MuxedAddress, amount: i128) {
        assert_with_error!(
            &env,
            to.id().is_none(),
            RWAError::IdentityVerificationFailed
        );
        from.require_auth();
        Self::send(&env, from, to.address(), amount, true, to.id());
    }

    fn force(env: &Env, from: Address, to: Address, amount: i128) {
        Self::verify_holder(env, to.clone());
        let sender = Self::snapshot(env, from);
        let receiver = Self::snapshot(env, to);
        Self::release(env, sender.clone(), amount);
        Self::move_units(env, sender, receiver, amount, TransferKind::Forced, None);
    }

    // A manager can move frozen units. Unlock only the amount that exceeds
    // the sender’s available balance. Recovery also moves the lock.
    pub fn forced_transfer(env: Env, from: Address, to: Address, amount: i128, operator: Address) {
        Self::check_manager(&env, operator);
        Self::force(&env, from, to, amount);
    }

    pub fn recover_balance(
        env: Env,
        old_account: Address,
        new_account: Address,
        operator: Address,
    ) -> bool {
        Self::check_manager(&env, operator);
        let identity = IdentityClient::new(&env, &Self::identity_verifier(env.clone()));
        identity.verify_identity(&new_account);
        let target = identity.recovery_target(&old_account);
        assert_with_error!(
            &env,
            target.is_some() && target.unwrap() == new_account,
            RWAError::IdentityMismatch
        );
        if Self::is_frozen(env.clone(), old_account.clone()) {
            Self::freeze_address(&env, new_account.clone(), true);
        }
        let sender = Self::snapshot(&env, old_account.clone());
        if sender.balance == 0 {
            return false;
        }
        assert_with_error!(
            &env,
            sender.frozen >= 0 && sender.frozen <= sender.balance,
            RWAError::InsufficientBalance
        );
        let receiver = Self::snapshot(&env, new_account.clone());
        let amount = sender.balance;
        let lock = sender.frozen;
        Self::release(&env, sender.clone(), amount);
        Self::move_units(&env, sender, receiver, amount, TransferKind::Recovery, None);
        if lock > 0 {
            Self::adjust_lock(&env, new_account.clone(), lock, true);
        }
        RecoverySuccess {
            old_account,
            new_account,
        }
        .publish(&env);
        true
    }

    pub fn allowance(env: Env, owner: Address, spender: Address) -> i128 {
        let persistent = env.storage().persistent();
        if env.ledger().sequence()
            <= persistent
                .get(&DataKey::Expiry((owner.clone(), spender.clone())))
                .unwrap_or(0)
        {
            persistent
                .get::<_, i128>(&DataKey::Limit((owner.clone(), spender.clone())))
                .unwrap_or(0)
        } else {
            0
        }
    }

    pub fn approve(
        env: Env,
        owner: Address,
        spender: Address,
        amount: i128,
        live_until_ledger: u32,
    ) {
        owner.require_auth();
        assert_with_error!(&env, amount >= 0, FungibleTokenError::LessThanZero);
        assert_with_error!(
            &env,
            live_until_ledger <= env.ledger().max_live_until_ledger()
                && (amount == 0 || live_until_ledger >= env.ledger().sequence()),
            FungibleTokenError::InvalidLiveUntilLedger
        );
        let persistent = env.storage().persistent();
        let key = (owner.clone(), spender.clone());
        persistent.set(&DataKey::Limit(key.clone()), &amount);
        persistent.set(&DataKey::Expiry(key), &live_until_ledger);
        Approve {
            owner,
            spender,
            amount,
            live_until_ledger,
        }
        .publish(&env);
    }

    pub fn transfer_from(env: Env, spender: Address, from: Address, to: Address, amount: i128) {
        spender.require_auth();
        let sender = Self::snapshot(&env, from.clone());
        let receiver = Self::snapshot(&env, to.clone());
        Self::validate_transfer(&env, sender.clone(), receiver.clone(), amount, true);
        assert_with_error!(&env, amount >= 0, FungibleTokenError::LessThanZero);
        let remaining = Self::allowance(env.clone(), from.clone(), spender.clone());
        assert_with_error!(
            &env,
            remaining >= amount,
            FungibleTokenError::InsufficientAllowance
        );
        if amount > 0 {
            env.storage().persistent().set(
                &DataKey::Limit((from.clone(), spender.clone())),
                &(remaining - amount),
            );
        }
        Self::move_units(
            &env,
            sender,
            receiver,
            amount,
            TransferKind::Delegated(spender),
            None,
        );
    }

    // The caller may repeat an account. Process every entry in order.
    fn check_lengths(env: &Env, first: u32, other: u32) {
        assert_with_error!(env, first == other, RWAError::BatchSizeMismatch);
    }

    pub fn batch_mint(env: Env, to_list: Vec<Address>, amounts: Vec<i128>, operator: Address) {
        Self::check_manager(&env, operator);
        Self::check_lengths(&env, to_list.len(), amounts.len());
        for i in 0..to_list.len() {
            let holder = to_list.get_unchecked(i);
            let units = amounts.get_unchecked(i);
            Self::issue(&env, holder, units);
        }
    }

    pub fn batch_burn(
        env: Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) {
        Self::check_manager(&env, operator);
        Self::check_lengths(&env, user_addresses.len(), amounts.len());
        for i in 0..user_addresses.len() {
            let owner = user_addresses.get_unchecked(i);
            Self::retire(&env, owner, amounts.get_unchecked(i));
        }
    }

    pub fn batch_transfer(env: Env, from: Address, recipients: Vec<Address>, amounts: Vec<i128>) {
        from.require_auth();
        Self::check_lengths(&env, recipients.len(), amounts.len());
        assert_with_error!(
            &env,
            !Self::paused(env.clone()),
            PausableError::EnforcedPause
        );
        Self::verify_holder(&env, from.clone());
        for i in 0..recipients.len() {
            // Match the SDK's zipped iterator. Decode both values before
            // reading account state, including when an element is invalid.
            let to = recipients.get_unchecked(i);
            let amount = amounts.get_unchecked(i);
            let sender = Self::snapshot(&env, from.clone());
            let recipient = Self::snapshot(&env, to);
            Self::validate_transfer(&env, sender.clone(), recipient.clone(), amount, false);
            Self::move_units(
                &env,
                sender,
                recipient,
                amount,
                TransferKind::Standard,
                None,
            );
        }
    }

    pub fn batch_forced_transfer(
        env: Env,
        from_list: Vec<Address>,
        to_list: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) {
        Self::check_manager(&env, operator);
        Self::check_lengths(&env, from_list.len(), to_list.len());
        Self::check_lengths(&env, to_list.len(), amounts.len());
        for i in 0..amounts.len() {
            let from = from_list.get_unchecked(i);
            let to = to_list.get_unchecked(i);
            Self::force(&env, from, to, amounts.get_unchecked(i));
        }
    }

    pub fn batch_set_address_frozen(
        env: Env,
        user_addresses: Vec<Address>,
        freeze_list: Vec<bool>,
        operator: Address,
    ) {
        Self::check_manager(&env, operator);
        Self::check_lengths(&env, user_addresses.len(), freeze_list.len());
        for i in 0..user_addresses.len() {
            let owner = user_addresses.get_unchecked(i);
            Self::freeze_address(&env, owner, freeze_list.get_unchecked(i));
        }
    }

    pub fn batch_freeze_partial_tokens(
        env: Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) {
        Self::check_manager(&env, operator);
        Self::check_lengths(&env, user_addresses.len(), amounts.len());
        for i in 0..amounts.len() {
            let owner = user_addresses.get_unchecked(i);
            Self::adjust_lock(&env, owner, amounts.get_unchecked(i), true);
        }
    }

    pub fn batch_unfreeze_partial_tokens(
        env: Env,
        user_addresses: Vec<Address>,
        amounts: Vec<i128>,
        operator: Address,
    ) {
        Self::check_manager(&env, operator);
        Self::check_lengths(&env, user_addresses.len(), amounts.len());
        for i in 0..amounts.len() {
            let owner = user_addresses.get_unchecked(i);
            Self::adjust_lock(&env, owner, amounts.get_unchecked(i), false);
        }
    }
}
