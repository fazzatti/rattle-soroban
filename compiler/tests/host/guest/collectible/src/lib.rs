#![no_std]
use soroban_sdk::{
    assert_with_error, contract, contracterror, contractevent, contractimpl, contracttype,
    symbol_short, Address, Bytes, Env, String, Symbol, I256,
};

// Live enumeration uses swap-and-remove. Burning never makes an ID reusable.

// Renew for 518,400 ledgers when the remaining lifetime reaches 501,120.
const TOKEN_TTL_THRESHOLD: u32 = 501_120;
const TOKEN_TTL: u32 = 518_400;

const ISSUER: Symbol = symbol_short!("Issuer");
const BASE_URI: Symbol = symbol_short!("BaseUri");
const NAME: Symbol = symbol_short!("Name");
const TICKER: Symbol = symbol_short!("Ticker");
const NEXT: Symbol = symbol_short!("Next");
const SUPPLY: Symbol = symbol_short!("Supply");

#[contracttype]
enum DataKey {
    Owner(u32),
    Count(Address),
    Index(u32),
    Tokens((Address, u32)),
    GlobalIndex(u32),
    GlobalTokens(u32),
    Approved(u32),
    Until(u32),
    Operators((Address, Address)),
    Royalty(u32),
}

#[contractevent(topics = ["burn"], data_format = "map")]
struct Burn {
    #[topic]
    from: Address,
    token_id: u32,
}

#[contractevent(topics = ["mint"], data_format = "map")]
struct Mint {
    #[topic]
    to: Address,
    token_id: u32,
}

#[contractevent(topics = ["approve"], data_format = "map")]
struct Approve {
    #[topic]
    approver: Address,
    #[topic]
    token_id: u32,
    approved: Address,
    live_until_ledger: u32,
}

#[contractevent(topics = ["transfer"], data_format = "map")]
struct Transfer {
    #[topic]
    from: Address,
    #[topic]
    to: Address,
    token_id: u32,
}

#[contractevent(topics = ["approve_for_all"], data_format = "map")]
struct ApproveForAll {
    #[topic]
    owner: Address,
    operator: Address,
    live_until_ledger: u32,
}

#[contracterror]
enum NonFungibleTokenError {
    NonExistentToken = 200,
    IncorrectOwner = 201,
    InsufficientApproval = 202,
    InvalidApprover = 203,
    InvalidLiveUntilLedger = 204,
    MathOverflow = 205,
    TokenIDsAreDepleted = 206,
    InvalidAmount = 207,
    TokenNotFoundInOwnerList = 208,
    TokenNotFoundInGlobalList = 209,
    UnsetMetadata = 210,
    BaseUriMaxLenExceeded = 211,
    InvalidRoyaltyAmount = 212,
    NameMaxLenExceeded = 213,
    SymbolMaxLenExceeded = 214,
}

#[contractevent(topics = ["range"], data_format = "vec")]
struct Batch {
    #[topic]
    to: Address,
    start: u32,
    count: u32,
}

#[contract]
pub struct Collectible;

#[contractimpl]
impl Collectible {
    pub fn __constructor(env: Env, uri: String, name: String, symbol: String, owner: Address) {
        assert_with_error!(
            &env,
            uri.len() <= 200,
            NonFungibleTokenError::BaseUriMaxLenExceeded
        );
        assert_with_error!(
            &env,
            name.len() <= 40,
            NonFungibleTokenError::NameMaxLenExceeded
        );
        assert_with_error!(
            &env,
            symbol.len() <= 10,
            NonFungibleTokenError::SymbolMaxLenExceeded
        );
        let instance = env.storage().instance();
        instance.set(&ISSUER, &owner);
        instance.set(&BASE_URI, &uri);
        instance.set(&NAME, &name);
        instance.set(&TICKER, &symbol);
        instance.set(&NEXT, &0u32);
        instance.set(&SUPPLY, &0u32);
        instance.set(&Symbol::new(&env, "DefaultRoyalty"), &(owner, 0u32));
    }

    pub fn name(env: Env) -> String {
        env.storage().instance().get(&NAME).unwrap()
    }

    pub fn symbol(env: Env) -> String {
        env.storage().instance().get(&TICKER).unwrap()
    }

    pub fn token_uri(env: Env, token_id: u32) -> String {
        Self::owner_of(env.clone(), token_id);
        let base: String = env.storage().instance().get(&BASE_URI).unwrap();
        if base.is_empty() {
            return base;
        }
        let mut n = token_id;
        let mut digits = Bytes::new(&env);

        while n > 0 || digits.is_empty() {
            digits.insert(0, (48 + n % 10) as u8);
            n /= 10;
        }
        let mut uri = base.to_bytes();
        uri.append(&digits);
        uri.to_string()
    }

    pub fn owner_of(env: Env, token_id: u32) -> Address {
        let persistent = env.storage().persistent();
        let key = DataKey::Owner(token_id);
        assert_with_error!(
            &env,
            persistent.has(&key),
            NonFungibleTokenError::NonExistentToken
        );
        persistent.extend_ttl(&key, TOKEN_TTL_THRESHOLD, TOKEN_TTL);
        persistent.get::<_, Address>(&key).unwrap()
    }

    pub fn balance(env: Env, account: Address) -> u32 {
        let persistent = env.storage().persistent();
        let key = DataKey::Count(account.clone());
        if let Some(value) = persistent.get::<_, u32>(&key) {
            persistent.extend_ttl(&key, TOKEN_TTL_THRESHOLD, TOKEN_TTL);
            value
        } else {
            0
        }
    }

    pub fn total_supply(env: Env) -> u32 {
        env.storage().instance().get(&SUPPLY).unwrap()
    }

    pub fn get_token_id(env: Env, index: u32) -> u32 {
        assert_with_error!(
            &env,
            index < env.storage().instance().get(&SUPPLY).unwrap(),
            NonFungibleTokenError::TokenNotFoundInGlobalList
        );
        let records = env.storage().persistent();
        let key = DataKey::GlobalTokens(index);
        records.extend_ttl(&key, TOKEN_TTL_THRESHOLD, TOKEN_TTL);
        records.get(&key).unwrap()
    }

    pub fn get_owner_token_id(env: Env, owner: Address, index: u32) -> u32 {
        assert_with_error!(
            &env,
            index
                < env
                    .storage()
                    .persistent()
                    .get::<_, u32>(&DataKey::Count(owner.clone()))
                    .unwrap_or(0),
            NonFungibleTokenError::TokenNotFoundInOwnerList
        );
        let records = env.storage().persistent();
        let key = DataKey::Tokens((owner.clone(), index));
        records.extend_ttl(&key, TOKEN_TTL_THRESHOLD, TOKEN_TTL);
        records.get(&key).unwrap()
    }

    fn assign(env: &Env, to: Address, id: u32) {
        let persistent = env.storage().persistent();
        let next = Self::balance(env.clone(), to.clone());
        assert_with_error!(env, next < u32::MAX, NonFungibleTokenError::MathOverflow);
        persistent.set(&DataKey::Owner(id), &to);
        persistent.set(&DataKey::Tokens((to.clone(), next)), &id);
        persistent.set(&DataKey::Index(id), &next);
        persistent.set(&DataKey::Count(to.clone()), &(next + 1));
    }

    fn issue(env: &Env, to: Address) -> u32 {
        let instance = env.storage().instance();
        let persistent = env.storage().persistent();
        let id: u32 = instance.get(&NEXT).unwrap();
        let pos: u32 = instance.get(&SUPPLY).unwrap();
        assert_with_error!(
            env,
            id < u32::MAX,
            NonFungibleTokenError::TokenIDsAreDepleted
        );
        assert_with_error!(env, pos < u32::MAX, NonFungibleTokenError::MathOverflow);
        Self::assign(env, to, id);
        persistent.set(&DataKey::GlobalTokens(pos), &id);
        persistent.set(&DataKey::GlobalIndex(id), &pos);
        instance.set(&SUPPLY, &(pos + 1));
        instance.set(&NEXT, &(id + 1));
        id
    }

    pub fn mint(env: Env, to: Address) -> u32 {
        env.storage()
            .instance()
            .get::<_, Address>(&ISSUER)
            .unwrap()
            .require_auth();
        let id = Self::issue(&env, to.clone());
        Mint { to, token_id: id }.publish(&env);
        id
    }

    pub fn mint_range(env: Env, to: Address, amount: u32) -> u32 {
        let instance = env.storage().instance();
        let persistent = env.storage().persistent();
        instance.get::<_, Address>(&ISSUER).unwrap().require_auth();
        assert_with_error!(
            &env,
            amount > 0 && amount <= 8,
            NonFungibleTokenError::InvalidAmount
        );
        let start: u32 = instance.get(&NEXT).unwrap();
        let pos: u32 = instance.get(&SUPPLY).unwrap();
        let owned = Self::balance(env.clone(), to.clone());

        for i in 0..amount {
            let id = start + i;
            persistent.set(&DataKey::Owner(id), &to);
            persistent.set(&DataKey::Tokens((to.clone(), owned + i)), &id);
            persistent.set(&DataKey::Index(id), &(owned + i));
            persistent.set(&DataKey::GlobalIndex(id), &(pos + i));
            persistent.set(&DataKey::GlobalTokens(pos + i), &id);
        }
        persistent.set(&DataKey::Count(to.clone()), &(owned + amount));
        instance.set(&SUPPLY, &(pos + amount));
        instance.set(&NEXT, &(start + amount));
        Batch {
            to,
            start,
            count: amount,
        }
        .publish(&env);
        start
    }

    pub fn get_approved(env: Env, token_id: u32) -> Option<Address> {
        let persistent = env.storage().persistent();
        Self::owner_of(env.clone(), token_id);
        if persistent.has(&DataKey::Approved(token_id))
            && env.ledger().sequence() <= persistent.get(&DataKey::Until(token_id)).unwrap()
        {
            Some(
                persistent
                    .get::<_, Address>(&DataKey::Approved(token_id))
                    .unwrap(),
            )
        } else {
            None
        }
    }

    pub fn is_approved_for_all(env: Env, owner: Address, operator: Address) -> bool {
        let until: u32 = env
            .storage()
            .persistent()
            .get(&DataKey::Operators((owner.clone(), operator.clone())))
            .unwrap_or(0);
        until > 0 && env.ledger().sequence() <= until
    }

    pub fn approve_for_all(env: Env, owner: Address, operator: Address, live_until_ledger: u32) {
        owner.require_auth();
        let key = DataKey::Operators((owner.clone(), operator.clone()));
        if live_until_ledger == 0 {
            env.storage().persistent().remove(&key);
        } else {
            Self::check_deadline(&env, live_until_ledger);
            env.storage().persistent().set(&key, &live_until_ledger);
        }
        ApproveForAll {
            owner,
            operator,
            live_until_ledger,
        }
        .publish(&env);
    }

    fn check_deadline(env: &Env, until: u32) {
        assert_with_error!(
            env,
            until >= env.ledger().sequence() && until <= env.ledger().max_live_until_ledger(),
            NonFungibleTokenError::InvalidLiveUntilLedger
        );
    }

    pub fn approve(
        env: Env,
        approver: Address,
        approved: Address,
        token_id: u32,
        live_until_ledger: u32,
    ) {
        let persistent = env.storage().persistent();
        approver.require_auth();
        let owner = Self::owner_of(env.clone(), token_id);
        assert_with_error!(
            &env,
            owner == approver
                || Self::is_approved_for_all(env.clone(), owner.clone(), approver.clone()),
            NonFungibleTokenError::InvalidApprover
        );
        let key = DataKey::Approved(token_id);
        // Approvals issued before this upgrade only have Until. Keep them
        // usable. New approvals also track when the host evicts the entry.
        let temporary = env.storage().temporary();
        if live_until_ledger == 0 {
            if let Some(revoked) = persistent.get::<_, Address>(&key) {
                let until: u32 = persistent.get(&DataKey::Until(token_id)).unwrap();
                if env.ledger().sequence() <= until || temporary.has(&token_id) {
                    Approve {
                        approver,
                        token_id,
                        approved: revoked,
                        live_until_ledger,
                    }
                    .publish(&env);
                }
                persistent.remove(&key);
            }
            persistent.remove(&DataKey::Until(token_id));
            temporary.remove(&token_id);
        } else {
            Self::check_deadline(&env, live_until_ledger);
            persistent.set(&key, &approved);
            persistent.set(&DataKey::Until(token_id), &live_until_ledger);
            let remaining = live_until_ledger - env.ledger().sequence();
            temporary.set(&token_id, &true);
            temporary.extend_ttl(&token_id, remaining, remaining);
            Approve {
                approver,
                token_id,
                approved,
                live_until_ledger,
            }
            .publish(&env);
        }
    }

    fn authorized(env: &Env, spender: Address, from: Address, id: u32) -> bool {
        let persistent = env.storage().persistent();
        let until: u32 = persistent
            .get(&DataKey::Operators((from.clone(), spender.clone())))
            .unwrap_or(0);
        spender == from
            || (until > 0 && until >= env.ledger().sequence())
            || (persistent.has(&DataKey::Approved(id))
                && persistent
                    .get::<_, Address>(&DataKey::Approved(id))
                    .unwrap()
                    == spender
                && persistent.get::<_, u32>(&DataKey::Until(id)).unwrap()
                    >= env.ledger().sequence())
    }

    fn detach(env: &Env, from: Address, id: u32) {
        let persistent = env.storage().persistent();
        assert_with_error!(
            env,
            Self::owner_of(env.clone(), id) == from,
            NonFungibleTokenError::IncorrectOwner
        );
        let i = persistent.get(&DataKey::Index(id)).unwrap();
        let last = Self::balance(env.clone(), from.clone()) - 1;
        let other = persistent
            .get(&DataKey::Tokens((from.clone(), last)))
            .unwrap();
        persistent.set(&DataKey::Tokens((from.clone(), i)), &other);
        persistent.set(&DataKey::Index(other), &i);
        persistent.remove(&DataKey::Tokens((from.clone(), last)));
        persistent.set(&DataKey::Count(from.clone()), &last);
        persistent.remove(&DataKey::Index(id));
        persistent.remove(&DataKey::Approved(id));
        persistent.remove(&DataKey::Until(id));
        env.storage().temporary().remove(&id);
    }

    fn move_token(env: &Env, from: Address, to: Address, id: u32) {
        if from == to {
            assert_with_error!(
                env,
                Self::owner_of(env.clone(), id) == from,
                NonFungibleTokenError::IncorrectOwner
            );
            env.storage().persistent().remove(&DataKey::Approved(id));
            env.storage().persistent().remove(&DataKey::Until(id));
            env.storage().temporary().remove(&id);
        } else {
            Self::detach(env, from.clone(), id);
            Self::assign(env, to.clone(), id);
        }
        Transfer {
            from,
            to,
            token_id: id,
        }
        .publish(env);
    }

    pub fn transfer(env: Env, from: Address, to: Address, token_id: u32) {
        from.require_auth();
        Self::move_token(&env, from, to, token_id);
    }

    pub fn transfer_from(env: Env, spender: Address, from: Address, to: Address, token_id: u32) {
        spender.require_auth();
        assert_with_error!(
            &env,
            env.storage().persistent().has(&DataKey::Owner(token_id)),
            NonFungibleTokenError::NonExistentToken
        );
        assert_with_error!(
            &env,
            Self::authorized(&env, spender, from.clone(), token_id),
            NonFungibleTokenError::InsufficientApproval
        );
        Self::move_token(&env, from, to, token_id);
    }

    fn destroy(env: &Env, from: Address, id: u32) {
        let instance = env.storage().instance();
        let persistent = env.storage().persistent();
        Self::detach(env, from.clone(), id);
        let i = persistent.get(&DataKey::GlobalIndex(id)).unwrap();
        let last = instance.get::<_, u32>(&SUPPLY).unwrap() - 1;
        let other = persistent.get(&DataKey::GlobalTokens(last)).unwrap();
        persistent.set(&DataKey::GlobalTokens(i), &other);
        persistent.set(&DataKey::GlobalIndex(other), &i);
        persistent.remove(&DataKey::GlobalTokens(last));
        persistent.remove(&DataKey::GlobalIndex(id));
        persistent.remove(&DataKey::Royalty(id));
        persistent.remove(&DataKey::Owner(id));
        instance.set(&SUPPLY, &last);
        Burn { from, token_id: id }.publish(env);
    }

    pub fn burn(env: Env, from: Address, token_id: u32) {
        from.require_auth();
        Self::destroy(&env, from, token_id);
    }

    pub fn burn_from(env: Env, spender: Address, from: Address, token_id: u32) {
        spender.require_auth();
        assert_with_error!(
            &env,
            env.storage().persistent().has(&DataKey::Owner(token_id)),
            NonFungibleTokenError::NonExistentToken
        );
        assert_with_error!(
            &env,
            Self::authorized(&env, spender, from.clone(), token_id),
            NonFungibleTokenError::InsufficientApproval
        );
        Self::destroy(&env, from, token_id);
    }

    fn manager(env: &Env, operator: Address) {
        operator.require_auth();
        assert_with_error!(
            env,
            operator == env.storage().instance().get(&ISSUER).unwrap(),
            NonFungibleTokenError::InsufficientApproval
        );
    }

    pub fn set_default_royalty(env: Env, receiver: Address, basis_points: u32, operator: Address) {
        Self::manager(&env, operator);
        assert_with_error!(
            &env,
            basis_points <= 10000,
            NonFungibleTokenError::InvalidRoyaltyAmount
        );
        env.storage().instance().set(
            &Symbol::new(&env, "DefaultRoyalty"),
            &(receiver, basis_points),
        );
    }

    pub fn set_token_royalty(
        env: Env,
        token_id: u32,
        receiver: Address,
        basis_points: u32,
        operator: Address,
    ) {
        let persistent = env.storage().persistent();
        Self::manager(&env, operator);
        assert_with_error!(
            &env,
            persistent.has(&DataKey::Owner(token_id)),
            NonFungibleTokenError::NonExistentToken
        );
        assert_with_error!(
            &env,
            basis_points <= 10000,
            NonFungibleTokenError::InvalidRoyaltyAmount
        );
        persistent.set(&DataKey::Royalty(token_id), &(receiver, basis_points));
    }

    pub fn remove_token_royalty(env: Env, token_id: u32, operator: Address) {
        Self::manager(&env, operator);
        env.storage()
            .persistent()
            .remove(&DataKey::Royalty(token_id));
    }

    pub fn mint_with_royalty(env: Env, to: Address, receiver: Address, basis_points: u32) -> u32 {
        env.storage()
            .instance()
            .get::<_, Address>(&ISSUER)
            .unwrap()
            .require_auth();
        assert_with_error!(
            &env,
            basis_points <= 10000,
            NonFungibleTokenError::InvalidRoyaltyAmount
        );
        let id = Self::issue(&env, to.clone());
        env.storage()
            .persistent()
            .set(&DataKey::Royalty(id), &(receiver, basis_points));
        Mint { to, token_id: id }.publish(&env);
        id
    }

    fn rate(env: &Env, id: u32) -> (Address, u32) {
        env.storage()
            .persistent()
            .get(&DataKey::Royalty(id))
            .unwrap_or(
                env.storage()
                    .instance()
                    .get(&Symbol::new(env, "DefaultRoyalty"))
                    .unwrap(),
            )
    }

    pub fn royalty_info(env: Env, token_id: u32, sale_price: i128) -> (Address, i128) {
        assert_with_error!(
            &env,
            env.storage().persistent().has(&DataKey::Owner(token_id)) && sale_price >= 0,
            NonFungibleTokenError::NonExistentToken
        );
        let terms = Self::rate(&env, token_id);
        let amount = I256::from_i128(&env, sale_price)
            .mul(&I256::from_i128(&env, terms.1 as i128))
            .div(&I256::from_i32(&env, 10000));
        (terms.0, amount.to_i128().unwrap())
    }
}
