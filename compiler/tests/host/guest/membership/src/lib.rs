#![no_std]
use soroban_sdk::{
    assert_with_error, contract, contracterror, contractevent, contractimpl, contracttype,
    symbol_short, Address, Env, Symbol,
};

const ADMIN: Symbol = symbol_short!("Admin");

#[contracttype]
enum DataKey {
    Expires(Address),
}

#[contracterror]
enum MembershipError {
    Expired = 1,
    Missing = 2,
}

#[contractevent(data_format = "single-value")]
struct Grant {
    #[topic]
    member: Address,
    until: u32,
}

#[contractevent(data_format = "single-value")]
struct Revoke {
    member: Address,
}

#[contract]
pub struct Membership;

#[contractimpl]
impl Membership {
    pub fn __constructor(env: Env, admin: Address) {
        env.storage().instance().set(&ADMIN, &admin);
    }

    pub fn grant(env: Env, member: Address, until: u32) {
        env.storage()
            .instance()
            .get::<_, Address>(&ADMIN)
            .unwrap()
            .require_auth();
        assert_with_error!(
            &env,
            until > env.ledger().sequence(),
            MembershipError::Expired
        );
        env.storage()
            .persistent()
            .set(&DataKey::Expires(member.clone()), &until);
        Grant { member, until }.publish(&env);
    }

    pub fn active(env: Env, member: Address) -> bool {
        let storage = env.storage().persistent();
        env.ledger().sequence() < storage.get(&DataKey::Expires(member)).unwrap_or(0)
    }

    pub fn revoke(env: Env, member: Address) {
        env.storage()
            .instance()
            .get::<_, Address>(&ADMIN)
            .unwrap()
            .require_auth();

        let storage = env.storage().persistent();
        assert_with_error!(
            &env,
            storage.has(&DataKey::Expires(member.clone())),
            MembershipError::Missing
        );
        storage.remove(&DataKey::Expires(member.clone()));
        Revoke { member }.publish(&env);
    }
}
