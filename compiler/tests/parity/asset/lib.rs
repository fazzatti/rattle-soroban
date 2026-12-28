#![no_std]
use soroban_sdk::{
    contract, contractimpl, symbol_short,
    token::{StellarAssetClient, StellarAssetInterface},
    Address, Env, MuxedAddress, String, Symbol,
};

const ASSET: Symbol = symbol_short!("ASSET");

#[contract]
pub struct Adapter;

#[contractimpl]
impl Adapter {
    pub fn bind(env: Env, asset: Address) {
        assert!(!env.storage().instance().has(&ASSET));
        env.storage().instance().set(&ASSET, &asset);
    }
}

#[contractimpl]
impl StellarAssetInterface for Adapter {
    fn allowance(env: Env, from: Address, spender: Address) -> i128 {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).allowance(&from, &spender)
    }

    fn approve(env: Env, from: Address, spender: Address, amount: i128, live_until_ledger: u32) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).approve(&from, &spender, &amount, &live_until_ledger)
    }

    fn balance(env: Env, id: Address) -> i128 {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).balance(&id)
    }

    fn transfer(env: Env, from: Address, to: MuxedAddress, amount: i128) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).transfer(&from, &to, &amount)
    }

    fn transfer_from(env: Env, spender: Address, from: Address, to: Address, amount: i128) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).transfer_from(&spender, &from, &to, &amount)
    }

    fn burn(env: Env, from: Address, amount: i128) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).burn(&from, &amount)
    }

    fn burn_from(env: Env, spender: Address, from: Address, amount: i128) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).burn_from(&spender, &from, &amount)
    }

    fn decimals(env: Env) -> u32 {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).decimals()
    }

    fn name(env: Env) -> String {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).name()
    }

    fn symbol(env: Env) -> String {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).symbol()
    }

    fn set_admin(env: Env, new_admin: Address) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).set_admin(&new_admin)
    }

    fn admin(env: Env) -> Address {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).admin()
    }

    fn set_authorized(env: Env, id: Address, authorize: bool) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).set_authorized(&id, &authorize)
    }

    fn authorized(env: Env, id: Address) -> bool {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).authorized(&id)
    }

    fn mint(env: Env, to: Address, amount: i128) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).mint(&to, &amount)
    }

    fn clawback(env: Env, from: Address, amount: i128) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).clawback(&from, &amount)
    }

    fn trust(env: Env, addr: Address) {
        let target: Address = env.storage().instance().get(&ASSET).unwrap();
        StellarAssetClient::new(&env, &target).trust(&addr)
    }
}
