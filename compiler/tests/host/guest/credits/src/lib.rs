#![no_std]
// Fixed issuance for a local workshop. The only way to destroy credits
// after registration is a holder or an approved spender signing a burn.
use soroban_sdk::{
    assert_with_error, contract, contracterror, contractevent, contractimpl, contracttype,
    token::TokenInterface, Address, Env, MuxedAddress, String,
};

#[contracttype]
enum Key {
    Balance(Address),
    Limit((Address, Address)),
    Expiry((Address, Address)),
}

#[contracterror]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum CreditError {
    Negative = 1,
    Insufficient = 2,
    Expired = 3,
    OverLimit = 4,
}

#[contractevent(topics = ["mint"], data_format = "single-value")]
pub struct Issued {
    #[topic]
    pub to: Address,
    pub amount: i128,
}

#[contractevent(topics = ["approve"], data_format = "vec")]
pub struct Approval {
    #[topic]
    pub from: Address,
    #[topic]
    pub spender: Address,
    pub amount: i128,
    pub live_until_ledger: u32,
}

#[contractevent(topics = ["transfer"], data_format = "map")]
pub struct Sent {
    #[topic]
    pub from: Address,
    #[topic]
    pub to: Address,
    pub amount: i128,
    pub to_muxed_id: Option<u64>,
}

#[contractevent(topics = ["transfer"], data_format = "single-value")]
pub struct Spent {
    #[topic]
    pub from: Address,
    #[topic]
    pub to: Address,
    pub amount: i128,
}

#[contractevent(topics = ["burn"], data_format = "single-value")]
pub struct Burned {
    #[topic]
    pub from: Address,
    pub amount: i128,
}

#[contract]
pub struct Credits;

#[contractimpl]
impl Credits {
    /// Issue the entire supply once, during registration.
    pub fn __constructor(env: Env, to: Address, amount: i128) {
        assert_with_error!(&env, amount >= 0, CreditError::Negative);
        env.storage()
            .persistent()
            .set(&Key::Balance(to.clone()), &amount);
        Issued { to, amount }.publish(&env);
    }
}

// Independent reference. A failed withdrawal must not read the recipient.
fn withdraw(env: &Env, owner: &Address, amount: i128) {
    assert_with_error!(env, amount >= 0, CreditError::Negative);
    let balance = Credits::balance(env.clone(), owner.clone());
    assert_with_error!(env, amount <= balance, CreditError::Insufficient);
    env.storage()
        .persistent()
        .set(&Key::Balance(owner.clone()), &(balance - amount));
}

fn move_units(e: &Env, from: &Address, to: &Address, amount: i128) {
    withdraw(e, from, amount);
    let receiver = Credits::balance(e.clone(), to.clone());
    let after = receiver.checked_add(amount).unwrap();
    e.storage()
        .persistent()
        .set(&Key::Balance(to.clone()), &after);
}

fn spend(e: &Env, from: &Address, spender: Address, amount: i128) {
    assert_with_error!(e, amount >= 0, CreditError::Negative);
    let pair = (from.clone(), spender);
    let store = e.storage().persistent();
    let end = store
        .get::<_, u32>(&Key::Expiry(pair.clone()))
        .unwrap_or_default();
    if amount != 0 {
        assert_with_error!(e, end >= e.ledger().sequence(), CreditError::Expired);
    }
    let left = store
        .get::<_, i128>(&Key::Limit(pair.clone()))
        .unwrap_or_default();
    assert_with_error!(e, left >= amount, CreditError::OverLimit);
    store.set(&Key::Limit(pair), &(left - amount));
}

#[contractimpl]
impl TokenInterface for Credits {
    fn name(env: Env) -> String {
        String::from_str(&env, "Workshop Credits")
    }
    fn symbol(env: Env) -> String {
        String::from_str(&env, "WORK")
    }
    fn decimals(_env: Env) -> u32 {
        0
    }
    fn balance(env: Env, id: Address) -> i128 {
        env.storage()
            .persistent()
            .get::<_, i128>(&Key::Balance(id))
            .unwrap_or_default()
    }
    fn allowance(env: Env, from: Address, spender: Address) -> i128 {
        let store = env.storage().persistent();
        let pair = (from, spender);
        let expiry = store
            .get::<_, u32>(&Key::Expiry(pair.clone()))
            .unwrap_or_default();
        if env.ledger().sequence() <= expiry {
            store.get::<_, i128>(&Key::Limit(pair)).unwrap_or_default()
        } else {
            0
        }
    }
    fn approve(env: Env, from: Address, spender: Address, amount: i128, live_until_ledger: u32) {
        from.require_auth();
        assert_with_error!(&env, amount >= 0, CreditError::Negative);
        if amount != 0 {
            assert_with_error!(
                &env,
                env.ledger().sequence() <= live_until_ledger,
                CreditError::Expired
            );
        }
        let store = env.storage().persistent();
        store.set(
            &Key::Expiry((from.clone(), spender.clone())),
            &live_until_ledger,
        );
        store.set(&Key::Limit((from.clone(), spender.clone())), &amount);
        Approval {
            from,
            spender,
            amount,
            live_until_ledger,
        }
        .publish(&env);
    }
    fn transfer(env: Env, from: Address, to: MuxedAddress, amount: i128) {
        from.require_auth();
        let recipient = to.address();
        move_units(&env, &from, &recipient, amount);
        Sent {
            from,
            to: recipient,
            amount,
            to_muxed_id: to.id(),
        }
        .publish(&env);
    }
    fn transfer_from(env: Env, spender: Address, from: Address, to: Address, amount: i128) {
        spender.require_auth();
        spend(&env, &from, spender, amount);
        move_units(&env, &from, &to, amount);
        Spent { from, to, amount }.publish(&env);
    }
    fn burn(env: Env, from: Address, amount: i128) {
        from.require_auth();
        withdraw(&env, &from, amount);
        Burned { from, amount }.publish(&env);
    }
    fn burn_from(env: Env, spender: Address, from: Address, amount: i128) {
        spender.require_auth();
        spend(&env, &from, spender, amount);
        withdraw(&env, &from, amount);
        Burned { from, amount }.publish(&env);
    }
}
