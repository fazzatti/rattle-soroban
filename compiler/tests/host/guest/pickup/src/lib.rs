#![no_std]
// A local custody example for a token with exact, direct transfers.
use soroban_sdk::{
    assert_with_error, contract, contracterror, contractevent, contractimpl, contracttype,
    symbol_short, token::TokenClient, Address, Env, Symbol,
};

const TOKEN: Symbol = symbol_short!("Token");

#[contracttype]
enum Key {
    Holds((Address, u64)),
}

#[contracttype]
#[derive(Clone)]
pub struct Hold {
    pub beneficiary: Address,
    pub amount: i128,
    pub deadline: u64,
    pub closed: bool,
}

#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum PickupError {
    Invalid = 1,
    Duplicate = 2,
    Missing = 3,
    Settled = 4,
    WrongWindow = 5,
}

#[contractevent(data_format = "vec")]
pub struct Funded {
    #[topic]
    pub sender: Address,
    #[topic]
    pub id: u64,
    #[topic]
    pub beneficiary: Address,
    pub amount: i128,
    pub deadline: u64,
}

#[contractevent(data_format = "vec")]
pub struct Released {
    #[topic]
    pub sender: Address,
    #[topic]
    pub id: u64,
    #[topic]
    pub recipient: Address,
    pub amount: i128,
    pub refund: bool,
}

#[contract]
pub struct Pickup;

#[contractimpl]
impl Pickup {
    /// Bind one trusted token at registration.
    pub fn __constructor(e: Env, token: Address) {
        e.storage().instance().set(&TOKEN, &token);
    }

    /// Move funds into custody under a fresh id in the sender's namespace.
    pub fn fund(
        e: Env,
        sender: Address,
        id: u64,
        beneficiary: Address,
        amount: i128,
        deadline: u64,
    ) {
        sender.require_auth();
        let here = e.current_contract_address();
        assert_with_error!(
            &e,
            sender != beneficiary
                && sender != here
                && beneficiary != here
                && amount > 0
                && deadline > e.ledger().timestamp(),
            PickupError::Invalid
        );
        let key = Key::Holds((sender.clone(), id));
        let store = e.storage().persistent();
        assert_with_error!(&e, !store.has(&key), PickupError::Duplicate);
        store.set(
            &key,
            &Hold {
                beneficiary: beneficiary.clone(),
                amount,
                deadline,
                closed: false,
            },
        );
        let token: Address = e.storage().instance().get(&TOKEN).unwrap();
        TokenClient::new(&e, &token).transfer(&sender, &here, &amount);
        Funded {
            sender,
            id,
            beneficiary,
            amount,
            deadline,
        }
        .publish(&e);
    }

    /// Read the retained receipt, including after a successful payout.
    pub fn receipt(e: Env, sender: Address, id: u64) -> Hold {
        let key = Key::Holds((sender, id));
        let store = e.storage().persistent();
        assert_with_error!(&e, store.has(&key), PickupError::Missing);
        store.get(&key).unwrap()
    }

    /// Claim before the deadline. At the deadline only the refund path remains.
    pub fn release(e: Env, sender: Address, id: u64, refund: bool) {
        let mut hold = Self::receipt(e.clone(), sender.clone(), id);
        assert_with_error!(&e, !hold.closed, PickupError::Settled);
        assert_with_error!(
            &e,
            refund == (e.ledger().timestamp() >= hold.deadline),
            PickupError::WrongWindow
        );
        let recipient = if refund {
            sender.clone()
        } else {
            hold.beneficiary.clone()
        };
        recipient.require_auth();
        hold.closed = true;
        e.storage()
            .persistent()
            .set(&Key::Holds((sender.clone(), id)), &hold);
        let token: Address = e.storage().instance().get(&TOKEN).unwrap();
        TokenClient::new(&e, &token).transfer(
            &e.current_contract_address(),
            &recipient,
            &hold.amount,
        );
        Released {
            sender,
            id,
            recipient,
            amount: hold.amount,
            refund,
        }
        .publish(&e);
    }
}
