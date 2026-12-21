#![no_std]
use soroban_sdk::{
    contract, contractimpl,
    token::{StellarAssetArgs, TokenArgs},
    Address, Env, IntoVal, MuxedAddress, Val, Vec,
};

#[contract]
pub struct Payloads;

#[contractimpl]
impl Payloads {
    pub fn token_allowance(e: Env, from: Address, spender: Address) -> Vec<Val> {
        TokenArgs::allowance(&from, &spender).into_val(&e)
    }

    pub fn token_approve(
        e: Env,
        from: Address,
        spender: Address,
        amount: i128,
        limit: u32,
    ) -> Vec<Val> {
        TokenArgs::approve(&from, &spender, &amount, &limit).into_val(&e)
    }

    pub fn token_balance(e: Env, owner: Address) -> Vec<Val> {
        TokenArgs::balance(&owner).into_val(&e)
    }

    pub fn token_transfer(e: Env, from: Address, to: MuxedAddress, amount: i128) -> Vec<Val> {
        TokenArgs::transfer(&from, &to, &amount).into_val(&e)
    }

    pub fn token_transfer_from(
        e: Env,
        spender: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> Vec<Val> {
        TokenArgs::transfer_from(&spender, &from, &to, &amount).into_val(&e)
    }

    pub fn token_burn(e: Env, from: Address, amount: i128) -> Vec<Val> {
        TokenArgs::burn(&from, &amount).into_val(&e)
    }

    pub fn token_burn_from(e: Env, spender: Address, from: Address, amount: i128) -> Vec<Val> {
        TokenArgs::burn_from(&spender, &from, &amount).into_val(&e)
    }

    pub fn token_decimals(e: Env) -> Vec<Val> {
        let args: () = TokenArgs::decimals();
        args.into_val(&e)
    }

    pub fn token_name(e: Env) -> Vec<Val> {
        let args: () = TokenArgs::name();
        args.into_val(&e)
    }

    pub fn token_symbol(e: Env) -> Vec<Val> {
        let args: () = TokenArgs::symbol();
        args.into_val(&e)
    }

    pub fn asset_allowance(e: Env, from: Address, spender: Address) -> Vec<Val> {
        StellarAssetArgs::allowance(&from, &spender).into_val(&e)
    }

    pub fn asset_approve(
        e: Env,
        from: Address,
        spender: Address,
        amount: i128,
        limit: u32,
    ) -> Vec<Val> {
        StellarAssetArgs::approve(&from, &spender, &amount, &limit).into_val(&e)
    }

    pub fn asset_balance(e: Env, owner: Address) -> Vec<Val> {
        StellarAssetArgs::balance(&owner).into_val(&e)
    }

    pub fn asset_transfer(e: Env, from: Address, to: MuxedAddress, amount: i128) -> Vec<Val> {
        StellarAssetArgs::transfer(&from, &to, &amount).into_val(&e)
    }

    pub fn asset_transfer_from(
        e: Env,
        spender: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> Vec<Val> {
        StellarAssetArgs::transfer_from(&spender, &from, &to, &amount).into_val(&e)
    }

    pub fn asset_burn(e: Env, from: Address, amount: i128) -> Vec<Val> {
        StellarAssetArgs::burn(&from, &amount).into_val(&e)
    }

    pub fn asset_burn_from(e: Env, spender: Address, from: Address, amount: i128) -> Vec<Val> {
        StellarAssetArgs::burn_from(&spender, &from, &amount).into_val(&e)
    }

    pub fn asset_decimals(e: Env) -> Vec<Val> {
        let args: () = StellarAssetArgs::decimals();
        args.into_val(&e)
    }

    pub fn asset_name(e: Env) -> Vec<Val> {
        let args: () = StellarAssetArgs::name();
        args.into_val(&e)
    }

    pub fn asset_symbol(e: Env) -> Vec<Val> {
        let args: () = StellarAssetArgs::symbol();
        args.into_val(&e)
    }

    pub fn asset_set_admin(e: Env, next: Address) -> Vec<Val> {
        StellarAssetArgs::set_admin(&next).into_val(&e)
    }

    pub fn asset_admin(e: Env) -> Vec<Val> {
        let args: () = StellarAssetArgs::admin();
        args.into_val(&e)
    }

    pub fn asset_set_authorized(e: Env, owner: Address, enabled: bool) -> Vec<Val> {
        StellarAssetArgs::set_authorized(&owner, &enabled).into_val(&e)
    }

    pub fn asset_authorized(e: Env, owner: Address) -> Vec<Val> {
        StellarAssetArgs::authorized(&owner).into_val(&e)
    }

    pub fn asset_mint(e: Env, to: Address, amount: i128) -> Vec<Val> {
        StellarAssetArgs::mint(&to, &amount).into_val(&e)
    }

    pub fn asset_clawback(e: Env, from: Address, amount: i128) -> Vec<Val> {
        StellarAssetArgs::clawback(&from, &amount).into_val(&e)
    }

    pub fn asset_trust(e: Env, owner: Address) -> Vec<Val> {
        StellarAssetArgs::trust(&owner).into_val(&e)
    }

    pub fn sign(e: Env, spender: Address, from: Address, to: Address, amount: i128) {
        let args = TokenArgs::transfer_from(&spender, &from, &to, &amount);
        spender.require_auth_for_args(args.into_val(&e));
    }
}
