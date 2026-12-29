#![no_std]

// Export SEP-41's parameter names and shared docs. The official library
// handles every balance, allowance, TTL, authorization and token event.
use soroban_sdk::{
    contract, contractimpl, contractmeta, token::TokenInterface, Address, Env, MuxedAddress, String,
};
use stellar_tokens::fungible::Base;

contractmeta!(
    key = "description",
    val = "Fixed issuance for SEP-41 Testnet comparisons."
);

#[contract]
pub struct Token;

#[contractimpl]
impl Token {
    /// Issue 100,000 tokens to the owner at seven decimal places.
    pub fn __constructor(env: Env, owner: Address) {
        Base::set_metadata(
            &env,
            7,
            String::from_str(&env, "SEP-41 Test Units"),
            String::from_str(&env, "TST41"),
        );
        Base::mint(&env, &owner, 1_000_000_000_000);
    }
}

#[contractimpl]
impl TokenInterface for Token {
    /// Return the unexpired amount the spender may use.
    fn allowance(env: Env, from: Address, spender: Address) -> i128 {
        Base::allowance(&env, &from, &spender)
    }

    /// Set the spender's allowance through the specified ledger.
    fn approve(env: Env, from: Address, spender: Address, amount: i128, live_until_ledger: u32) {
        Base::approve(&env, &from, &spender, amount, live_until_ledger);
    }

    /// Return the balance of the given address.
    fn balance(env: Env, id: Address) -> i128 {
        Base::balance(&env, &id)
    }

    /// Transfer units to a plain or muxed destination.
    fn transfer(env: Env, from: Address, to: MuxedAddress, amount: i128) {
        Base::transfer(&env, &from, &to, amount);
    }

    /// Spend an allowance to transfer units.
    fn transfer_from(env: Env, spender: Address, from: Address, to: Address, amount: i128) {
        Base::transfer_from(&env, &spender, &from, &to, amount);
    }

    /// Burn units from the caller's balance.
    fn burn(env: Env, from: Address, amount: i128) {
        Base::burn(&env, &from, amount);
    }

    /// Spend an allowance to burn units.
    fn burn_from(env: Env, spender: Address, from: Address, amount: i128) {
        Base::burn_from(&env, &spender, &from, amount);
    }

    /// Return the number of decimal places.
    fn decimals(env: Env) -> u32 {
        Base::decimals(&env)
    }

    /// Return the token name.
    fn name(env: Env) -> String {
        Base::name(&env)
    }

    /// Return the token symbol.
    fn symbol(env: Env) -> String {
        Base::symbol(&env)
    }
}
