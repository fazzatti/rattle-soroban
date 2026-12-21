#![no_std]
use soroban_sdk::{
    assert_with_error, contract, contracterror, contractevent, contractimpl, contracttype,
    symbol_short, token, Address, Env, MuxedAddress, String, Symbol, I256,
};

// Price one virtual unit of the asset against 10^decimals_offset virtual
// shares. Calculate in I256 and round in favor of the existing pool.

// Renew for 518,400 ledgers when the remaining lifetime reaches 501,120.
const TOKEN_TTL_THRESHOLD: u32 = 501_120;
const TOKEN_TTL: u32 = 518_400;

const NAME: Symbol = symbol_short!("Name");
const TICKER: Symbol = symbol_short!("Ticker");
const DECIMALS: Symbol = symbol_short!("Decimals");
const VIRTUAL: Symbol = symbol_short!("Virtual");
const ASSET: Symbol = symbol_short!("Asset");
const SUPPLY: Symbol = symbol_short!("Supply");

#[contracttype]
enum DataKey {
    Shares(Address),
    Allowance((Address, Address)),
    Expiry((Address, Address)),
}

#[contracterror]
enum SorobanFixedPointError {
    Overflow = 1500,
    DivisionByZero = 1501,
    InvalidBase = 1502,
}

#[contractevent(topics = ["deposit"], data_format = "map")]
struct Deposit {
    #[topic]
    operator: Address,
    #[topic]
    from: Address,
    #[topic]
    receiver: Address,
    assets: i128,
    shares: i128,
}

#[contractevent(topics = ["withdraw"], data_format = "map")]
struct Withdraw {
    #[topic]
    operator: Address,
    #[topic]
    receiver: Address,
    #[topic]
    owner: Address,
    assets: i128,
    shares: i128,
}

#[contracterror]
enum VaultTokenError {
    VaultAssetAddressNotSet = 400,
    VaultAssetAddressAlreadySet = 401,
    VaultVirtualDecimalsOffsetAlreadySet = 402,
    VaultInvalidAssetsAmount = 403,
    VaultInvalidSharesAmount = 404,
    VaultExceededMaxDeposit = 405,
    VaultExceededMaxMint = 406,
    VaultExceededMaxWithdraw = 407,
    VaultExceededMaxRedeem = 408,
    VaultMaxDecimalsOffsetExceeded = 409,
    MathOverflow = 410,
    VaultZeroShares = 411,
    VaultZeroAssets = 412,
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
pub struct Vault;

#[contractimpl]
impl Vault {
    pub fn __constructor(
        env: Env,
        name: String,
        symbol: String,
        asset: Address,
        decimals_offset: u32,
    ) {
        let instance = env.storage().instance();
        assert_with_error!(
            &env,
            decimals_offset <= 10,
            VaultTokenError::VaultMaxDecimalsOffsetExceeded
        );
        let mut scale: i128 = 1;

        for _i in 0..decimals_offset {
            scale *= 10;
        }
        instance.set(&NAME, &name);
        instance.set(&TICKER, &symbol);
        let underlying = token::TokenClient::new(&env, &asset).decimals();
        assert_with_error!(
            &env,
            underlying <= u32::MAX - decimals_offset,
            VaultTokenError::MathOverflow
        );
        instance.set(&DECIMALS, &(underlying + decimals_offset));
        instance.set(&VIRTUAL, &scale);
        instance.set(&ASSET, &asset);
        instance.set(&SUPPLY, &0i128);
    }

    pub fn query_asset(env: Env) -> Address {
        env.storage().instance().get(&ASSET).unwrap()
    }

    pub fn total_assets(env: Env) -> i128 {
        let assets = token::TokenClient::new(&env, &env.storage().instance().get(&ASSET).unwrap())
            .balance(&env.current_contract_address());
        assert_with_error!(&env, assets >= 0, VaultTokenError::VaultInvalidAssetsAmount);
        assets
    }

    pub fn total_supply(env: Env) -> i128 {
        let supply: i128 = env.storage().instance().get(&SUPPLY).unwrap();
        assert_with_error!(&env, supply >= 0, VaultTokenError::VaultInvalidSharesAmount);
        supply
    }

    pub fn balance(env: Env, account: Address) -> i128 {
        let persistent = env.storage().persistent();
        let key = DataKey::Shares(account.clone());
        if let Some(value) = persistent.get::<_, i128>(&key) {
            persistent.extend_ttl(&key, TOKEN_TTL_THRESHOLD, TOKEN_TTL);
            value
        } else {
            0
        }
    }

    pub fn decimals(env: Env) -> u32 {
        // The previous layout stores 10^offset. Recover the offset so a
        // change in the underlying token's precision is reflected immediately.
        let mut scale: i128 = env.storage().instance().get(&VIRTUAL).unwrap();
        let mut offset = 0u32;
        while scale > 1 {
            scale /= 10;
            offset += 1;
        }
        let asset = Self::query_asset(env.clone());
        let underlying = token::TokenClient::new(&env, &asset).decimals();
        assert_with_error!(
            &env,
            underlying <= u32::MAX - offset,
            VaultTokenError::MathOverflow
        );
        underlying + offset
    }

    pub fn name(env: Env) -> String {
        env.storage().instance().get(&NAME).unwrap()
    }

    pub fn symbol(env: Env) -> String {
        env.storage().instance().get(&TICKER).unwrap()
    }

    fn priced_supply(env: &Env) -> I256 {
        let scale: i128 = env.storage().instance().get(&VIRTUAL).unwrap();
        let supply = Self::total_supply(env.clone());
        assert_with_error!(
            env,
            scale > 0 && supply <= i128::MAX - scale,
            VaultTokenError::MathOverflow
        );
        I256::from_i128(env, supply + scale)
    }

    fn priced_assets(env: &Env) -> I256 {
        let held = Self::total_assets(env.clone());
        assert_with_error!(env, held < i128::MAX, VaultTokenError::MathOverflow);
        I256::from_i128(env, held + 1)
    }

    fn ratio(env: &Env, amount: i128, numerator: I256, divisor: I256, round_up: bool) -> i128 {
        let product = I256::from_i128(env, amount).mul(&numerator);
        let quotient = product.div(&divisor);
        let value = if round_up && quotient.mul(&divisor) < product {
            quotient.add(&I256::from_i32(env, 1)).to_i128()
        } else {
            quotient.to_i128()
        };
        assert_with_error!(env, value.is_some(), SorobanFixedPointError::Overflow);
        value.unwrap()
    }

    pub fn convert_to_shares(env: Env, assets: i128) -> i128 {
        assert_with_error!(&env, assets >= 0, VaultTokenError::VaultInvalidAssetsAmount);
        if assets == 0 {
            return 0;
        }
        Self::ratio(
            &env,
            assets,
            Self::priced_supply(&env),
            Self::priced_assets(&env),
            false,
        )
    }

    pub fn convert_to_assets(env: Env, shares: i128) -> i128 {
        assert_with_error!(&env, shares >= 0, VaultTokenError::VaultInvalidSharesAmount);
        if shares == 0 {
            return 0;
        }
        Self::ratio(
            &env,
            shares,
            Self::priced_assets(&env),
            Self::priced_supply(&env),
            false,
        )
    }

    pub fn preview_deposit(env: Env, assets: i128) -> i128 {
        Self::convert_to_shares(env.clone(), assets)
    }

    pub fn preview_mint(env: Env, shares: i128) -> i128 {
        assert_with_error!(&env, shares >= 0, VaultTokenError::VaultInvalidSharesAmount);
        if shares == 0 {
            return 0;
        }
        Self::ratio(
            &env,
            shares,
            Self::priced_assets(&env),
            Self::priced_supply(&env),
            true,
        )
    }

    pub fn preview_withdraw(env: Env, assets: i128) -> i128 {
        assert_with_error!(&env, assets >= 0, VaultTokenError::VaultInvalidAssetsAmount);
        if assets == 0 {
            return 0;
        }
        Self::ratio(
            &env,
            assets,
            Self::priced_supply(&env),
            Self::priced_assets(&env),
            true,
        )
    }

    pub fn preview_redeem(env: Env, shares: i128) -> i128 {
        Self::convert_to_assets(env.clone(), shares)
    }

    // Virtual shares consume part of the representable supply.
    fn supply_limit(env: &Env) -> i128 {
        let scale: i128 = env.storage().instance().get(&VIRTUAL).unwrap();
        assert_with_error!(env, scale > 0, VaultTokenError::MathOverflow);
        let supply = Self::total_supply(env.clone());
        if supply >= i128::MAX - scale {
            0
        } else {
            i128::MAX - scale - supply
        }
    }

    pub fn max_mint(env: Env, receiver: Address) -> i128 {
        let _receiver = receiver;
        let limit = Self::supply_limit(&env);
        if limit == 0 {
            return 0;
        }
        let held = Self::total_assets(env.clone());
        if held == i128::MAX {
            return 0;
        }
        let effective = Self::priced_supply(&env);
        let max = I256::from_i128(&env, i128::MAX);
        let price = I256::from_i128(&env, held + 1);
        let available = max
            .mul(&effective)
            .div(&price)
            .to_i128()
            .unwrap_or(i128::MAX);
        if limit <= available {
            limit
        } else {
            available
        }
    }

    // The last amount before rounding would mint one share over the limit.
    pub fn max_deposit(env: Env, receiver: Address) -> i128 {
        let limit = Self::max_mint(env.clone(), receiver);
        if limit == 0 {
            return 0;
        }
        let held = Self::total_assets(env.clone());
        if held == i128::MAX {
            return 0;
        }
        let supply = Self::priced_supply(&env);
        let price = I256::from_i128(&env, held + 1);
        let one = I256::from_i32(&env, 1);
        let next = I256::from_i128(&env, limit + 1);
        let cost = price.mul(&next).add(&supply).sub(&one).div(&supply);
        if cost > I256::from_i128(&env, i128::MAX) {
            i128::MAX
        } else {
            cost.to_i128().unwrap() - 1
        }
    }

    pub fn max_redeem(env: Env, owner: Address) -> i128 {
        let shares = Self::balance(env.clone(), owner);
        if Self::convert_to_assets(env.clone(), shares) == 0 {
            0
        } else {
            shares
        }
    }

    pub fn max_withdraw(env: Env, owner: Address) -> i128 {
        let shares = Self::balance(env.clone(), owner);
        Self::convert_to_assets(env, shares)
    }

    fn enter(
        env: &Env,
        operator: Address,
        from: Address,
        receiver: Address,
        assets: i128,
        shares: i128,
    ) {
        let instance = env.storage().instance();
        let vault = env.current_contract_address();
        assert_with_error!(
            env,
            shares <= Self::supply_limit(env),
            VaultTokenError::MathOverflow
        );
        if operator == from {
            token::TokenClient::new(env, &instance.get(&ASSET).unwrap())
                .transfer(&from, &vault, &assets);
        } else {
            token::TokenClient::new(env, &instance.get(&ASSET).unwrap())
                .transfer_from(&operator, &from, &vault, &assets);
        }
        env.storage().persistent().set(
            &DataKey::Shares(receiver.clone()),
            &(Self::balance(env.clone(), receiver.clone()) + shares),
        );
        instance.set(&SUPPLY, &(Self::total_supply(env.clone()) + shares));
        Deposit {
            operator,
            from,
            receiver,
            assets,
            shares,
        }
        .publish(env);
    }

    pub fn deposit(
        env: Env,
        assets: i128,
        receiver: Address,
        from: Address,
        operator: Address,
    ) -> i128 {
        operator.require_auth();
        let shares = Self::preview_deposit(env.clone(), assets);
        assert_with_error!(
            &env,
            shares <= Self::supply_limit(&env),
            VaultTokenError::VaultExceededMaxDeposit
        );
        assert_with_error!(
            &env,
            assets == 0 || shares > 0,
            VaultTokenError::VaultZeroShares
        );
        Self::enter(&env, operator, from, receiver, assets, shares);
        shares
    }

    pub fn mint(
        env: Env,
        shares: i128,
        receiver: Address,
        from: Address,
        operator: Address,
    ) -> i128 {
        operator.require_auth();
        let limit = Self::max_mint(env.clone(), receiver.clone());
        assert_with_error!(&env, shares <= limit, VaultTokenError::VaultExceededMaxMint);
        let assets = Self::preview_mint(env.clone(), shares);
        Self::enter(&env, operator, from, receiver, assets, shares);
        assets
    }

    pub fn allowance(env: Env, owner: Address, spender: Address) -> i128 {
        let persistent = env.storage().persistent();
        if env.ledger().sequence()
            <= persistent
                .get(&DataKey::Expiry((owner.clone(), spender.clone())))
                .unwrap_or(0)
        {
            persistent
                .get::<_, i128>(&DataKey::Allowance((owner.clone(), spender.clone())))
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
        let persistent = env.storage().persistent();
        owner.require_auth();
        assert_with_error!(&env, amount >= 0, FungibleTokenError::LessThanZero);
        assert_with_error!(
            &env,
            live_until_ledger <= env.ledger().max_live_until_ledger()
                && (amount == 0 || live_until_ledger >= env.ledger().sequence()),
            FungibleTokenError::InvalidLiveUntilLedger
        );
        persistent.set(
            &DataKey::Allowance((owner.clone(), spender.clone())),
            &amount,
        );
        persistent.set(
            &DataKey::Expiry((owner.clone(), spender.clone())),
            &live_until_ledger,
        );
        Approve {
            owner,
            spender,
            amount,
            live_until_ledger,
        }
        .publish(&env);
    }

    fn spend(env: &Env, owner: Address, operator: Address, shares: i128) {
        assert_with_error!(env, shares >= 0, FungibleTokenError::LessThanZero);
        if shares > 0 {
            let remaining = Self::allowance(env.clone(), owner.clone(), operator.clone());
            assert_with_error!(
                env,
                shares <= remaining,
                FungibleTokenError::InsufficientAllowance
            );
            env.storage().persistent().set(
                &DataKey::Allowance((owner.clone(), operator.clone())),
                &(remaining - shares),
            );
        }
    }

    fn exit(
        env: &Env,
        operator: Address,
        owner: Address,
        receiver: Address,
        assets: i128,
        shares: i128,
    ) {
        let instance = env.storage().instance();
        let vault = env.current_contract_address();
        if operator != owner {
            Self::spend(env, owner.clone(), operator.clone(), shares);
        }
        assert_with_error!(
            env,
            shares <= Self::balance(env.clone(), owner.clone())
                && shares <= Self::total_supply(env.clone()),
            FungibleTokenError::InsufficientBalance
        );
        env.storage().persistent().set(
            &DataKey::Shares(owner.clone()),
            &(Self::balance(env.clone(), owner.clone()) - shares),
        );
        instance.set(&SUPPLY, &(Self::total_supply(env.clone()) - shares));
        token::TokenClient::new(env, &instance.get(&ASSET).unwrap())
            .transfer(&vault, &receiver, &assets);
        Withdraw {
            operator,
            receiver,
            owner,
            assets,
            shares,
        }
        .publish(env);
    }

    pub fn withdraw(
        env: Env,
        assets: i128,
        receiver: Address,
        owner: Address,
        operator: Address,
    ) -> i128 {
        operator.require_auth();
        let limit = Self::max_withdraw(env.clone(), owner.clone());
        assert_with_error!(
            &env,
            assets <= limit,
            VaultTokenError::VaultExceededMaxWithdraw
        );
        let shares = Self::preview_withdraw(env.clone(), assets);
        Self::exit(&env, operator, owner, receiver, assets, shares);
        shares
    }

    pub fn redeem(
        env: Env,
        shares: i128,
        receiver: Address,
        owner: Address,
        operator: Address,
    ) -> i128 {
        operator.require_auth();
        let limit = Self::max_redeem(env.clone(), owner.clone());
        assert_with_error!(
            &env,
            shares <= limit,
            VaultTokenError::VaultExceededMaxRedeem
        );
        let assets = Self::preview_redeem(env.clone(), shares);
        assert_with_error!(
            &env,
            shares == 0 || assets > 0,
            VaultTokenError::VaultZeroAssets
        );
        Self::exit(&env, operator, owner, receiver, assets, shares);
        assets
    }

    fn move_shares(env: &Env, from: Address, to: Address, amount: i128, muxed_id: Option<u64>) {
        let persistent = env.storage().persistent();
        assert_with_error!(env, amount >= 0, FungibleTokenError::LessThanZero);
        assert_with_error!(
            env,
            amount <= Self::balance(env.clone(), from.clone()),
            FungibleTokenError::InsufficientBalance
        );
        persistent.set(
            &DataKey::Shares(from.clone()),
            &(Self::balance(env.clone(), from.clone()) - amount),
        );
        persistent.set(
            &DataKey::Shares(to.clone()),
            &(Self::balance(env.clone(), to.clone()) + amount),
        );
        if muxed_id.is_some() {
            MuxedTransfer {
                from,
                to,
                amount,
                to_muxed_id: muxed_id,
            }
            .publish(env);
        } else {
            Transfer { from, to, amount }.publish(env);
        }
    }

    pub fn transfer(env: Env, from: Address, to: MuxedAddress, amount: i128) {
        from.require_auth();
        Self::move_shares(&env, from, to.address(), amount, to.id());
    }

    pub fn transfer_from(env: Env, spender: Address, from: Address, to: Address, amount: i128) {
        spender.require_auth();
        Self::spend(&env, from.clone(), spender, amount);
        Self::move_shares(&env, from, to, amount, None);
    }
}
