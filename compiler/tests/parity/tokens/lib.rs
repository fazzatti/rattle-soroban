#![no_std]
use soroban_sdk::{
    contract, contractimpl,
    token::{StellarAssetClient, TokenClient},
    Address, Env, MuxedAddress, String,
};

fn amount(c: &TokenClient<'_>, who: &Address) -> i128 {
    c.balance(who)
}

#[contract]
pub struct Treasury;

#[contractimpl]
impl Treasury {
    pub fn metadata(e: Env, asset: Address) -> (String, String, u32) {
        let t = TokenClient::new(&e, &asset);
        (t.name(), t.symbol(), t.decimals())
    }

    pub fn lookup(e: Env, asset: Address, owner: Address, spender: Address) -> (i128, i128) {
        let t = TokenClient::new(&e, &asset);
        (t.balance(&owner), t.allowance(&owner, &spender))
    }

    pub fn balances(e: Env, asset: Address, owner: Address, other: Address) -> (i128, i128) {
        let t = TokenClient::new(&e, &asset);
        (amount(&t, &owner), amount(&t, &other))
    }

    pub fn send(e: Env, asset: Address, from: Address, to: MuxedAddress, amount: i128) {
        from.require_auth();
        TokenClient::new(&e, &asset).transfer(&from, &to, &amount);
    }

    pub fn attempt(e: Env, asset: Address, from: Address, to: MuxedAddress, amount: i128) -> bool {
        from.require_auth();
        let status = TokenClient::new(&e, &asset).try_transfer(&from, &to, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn approve(
        e: Env,
        asset: Address,
        from: Address,
        operator: Address,
        amount: i128,
        limit: u32,
    ) {
        from.require_auth();
        TokenClient::new(&e, &asset).approve(&from, &operator, &amount, &limit);
    }

    pub fn pay(
        e: Env,
        asset: Address,
        operator: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) {
        operator.require_auth();
        TokenClient::new(&e, &asset).transfer_from(&operator, &from, &to, &amount);
    }

    pub fn burn(e: Env, asset: Address, from: Address, amount: i128) {
        from.require_auth();
        TokenClient::new(&e, &asset).burn(&from, &amount);
    }

    pub fn retire(e: Env, asset: Address, operator: Address, from: Address, amount: i128) {
        operator.require_auth();
        TokenClient::new(&e, &asset).burn_from(&operator, &from, &amount);
    }

    pub fn policy(e: Env, asset: Address, id: Address) -> (Address, bool) {
        let a = StellarAssetClient::new(&e, &asset);
        (a.admin(), a.authorized(&id))
    }

    pub fn authorize(e: Env, asset: Address, admin: Address, id: Address, enabled: bool) {
        admin.require_auth();
        StellarAssetClient::new(&e, &asset).set_authorized(&id, &enabled);
    }

    pub fn rotate(e: Env, asset: Address, admin: Address, next: Address) {
        admin.require_auth();
        StellarAssetClient::new(&e, &asset).set_admin(&next);
    }

    pub fn issue(e: Env, asset: Address, admin: Address, to: Address, amount: i128) {
        admin.require_auth();
        StellarAssetClient::new(&e, &asset).mint(&to, &amount);
    }

    pub fn recover(e: Env, asset: Address, admin: Address, from: Address, amount: i128) {
        admin.require_auth();
        StellarAssetClient::new(&e, &asset).clawback(&from, &amount);
    }

    pub fn prepare(e: Env, asset: Address, id: Address) {
        StellarAssetClient::new(&e, &asset).trust(&id);
    }

    pub fn asset_metadata(e: Env, asset: Address) -> (String, String, u32) {
        let t = StellarAssetClient::new(&e, &asset);
        (t.name(), t.symbol(), t.decimals())
    }

    pub fn asset_lookup(e: Env, asset: Address, owner: Address, spender: Address) -> (i128, i128) {
        let t = StellarAssetClient::new(&e, &asset);
        (t.balance(&owner), t.allowance(&owner, &spender))
    }

    pub fn asset_send(e: Env, asset: Address, from: Address, to: MuxedAddress, amount: i128) {
        from.require_auth();
        StellarAssetClient::new(&e, &asset).transfer(&from, &to, &amount);
    }

    pub fn asset_approve(
        e: Env,
        asset: Address,
        from: Address,
        operator: Address,
        amount: i128,
        limit: u32,
    ) {
        from.require_auth();
        StellarAssetClient::new(&e, &asset).approve(&from, &operator, &amount, &limit);
    }

    pub fn asset_pay(
        e: Env,
        asset: Address,
        operator: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) {
        operator.require_auth();
        StellarAssetClient::new(&e, &asset).transfer_from(&operator, &from, &to, &amount);
    }

    pub fn asset_burn(e: Env, asset: Address, from: Address, amount: i128) {
        from.require_auth();
        StellarAssetClient::new(&e, &asset).burn(&from, &amount);
    }

    pub fn asset_retire(e: Env, asset: Address, operator: Address, from: Address, amount: i128) {
        operator.require_auth();
        StellarAssetClient::new(&e, &asset).burn_from(&operator, &from, &amount);
    }

    pub fn maybe_allowance(
        e: Env,
        asset: Address,
        from: Address,
        spender: Address,
    ) -> Option<i128> {
        match TokenClient::new(&e, &asset).try_allowance(&from, &spender) {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn maybe_approve(
        e: Env,
        asset: Address,
        from: Address,
        spender: Address,
        amount: i128,
        limit: u32,
    ) -> bool {
        from.require_auth();
        let status = TokenClient::new(&e, &asset).try_approve(&from, &spender, &amount, &limit);
        matches!(status, Ok(Ok(())))
    }

    pub fn maybe_balance(e: Env, asset: Address, owner: Address) -> Option<i128> {
        match TokenClient::new(&e, &asset).try_balance(&owner) {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn maybe_transfer_from(
        e: Env,
        asset: Address,
        spender: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> bool {
        spender.require_auth();
        let status = TokenClient::new(&e, &asset).try_transfer_from(&spender, &from, &to, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn maybe_burn(e: Env, asset: Address, from: Address, amount: i128) -> bool {
        from.require_auth();
        let status = TokenClient::new(&e, &asset).try_burn(&from, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn maybe_burn_from(
        e: Env,
        asset: Address,
        spender: Address,
        from: Address,
        amount: i128,
    ) -> bool {
        spender.require_auth();
        let status = TokenClient::new(&e, &asset).try_burn_from(&spender, &from, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn maybe_decimals(e: Env, asset: Address) -> Option<u32> {
        match TokenClient::new(&e, &asset).try_decimals() {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn maybe_name(e: Env, asset: Address) -> Option<String> {
        match TokenClient::new(&e, &asset).try_name() {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn maybe_symbol(e: Env, asset: Address) -> Option<String> {
        match TokenClient::new(&e, &asset).try_symbol() {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn asset_maybe_allowance(
        e: Env,
        asset: Address,
        from: Address,
        spender: Address,
    ) -> Option<i128> {
        match StellarAssetClient::new(&e, &asset).try_allowance(&from, &spender) {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn asset_maybe_approve(
        e: Env,
        asset: Address,
        from: Address,
        spender: Address,
        amount: i128,
        limit: u32,
    ) -> bool {
        from.require_auth();
        let status =
            StellarAssetClient::new(&e, &asset).try_approve(&from, &spender, &amount, &limit);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_balance(e: Env, asset: Address, owner: Address) -> Option<i128> {
        match StellarAssetClient::new(&e, &asset).try_balance(&owner) {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn asset_maybe_transfer(
        e: Env,
        asset: Address,
        from: Address,
        to: MuxedAddress,
        amount: i128,
    ) -> bool {
        from.require_auth();
        let status = StellarAssetClient::new(&e, &asset).try_transfer(&from, &to, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_transfer_from(
        e: Env,
        asset: Address,
        spender: Address,
        from: Address,
        to: Address,
        amount: i128,
    ) -> bool {
        spender.require_auth();
        let status =
            StellarAssetClient::new(&e, &asset).try_transfer_from(&spender, &from, &to, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_burn(e: Env, asset: Address, from: Address, amount: i128) -> bool {
        from.require_auth();
        let status = StellarAssetClient::new(&e, &asset).try_burn(&from, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_burn_from(
        e: Env,
        asset: Address,
        spender: Address,
        from: Address,
        amount: i128,
    ) -> bool {
        spender.require_auth();
        let status = StellarAssetClient::new(&e, &asset).try_burn_from(&spender, &from, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_decimals(e: Env, asset: Address) -> Option<u32> {
        match StellarAssetClient::new(&e, &asset).try_decimals() {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn asset_maybe_name(e: Env, asset: Address) -> Option<String> {
        match StellarAssetClient::new(&e, &asset).try_name() {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn asset_maybe_symbol(e: Env, asset: Address) -> Option<String> {
        match StellarAssetClient::new(&e, &asset).try_symbol() {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn asset_maybe_set_admin(e: Env, asset: Address, admin: Address, next: Address) -> bool {
        admin.require_auth();
        let status = StellarAssetClient::new(&e, &asset).try_set_admin(&next);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_admin(e: Env, asset: Address) -> Option<Address> {
        match StellarAssetClient::new(&e, &asset).try_admin() {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn asset_maybe_set_authorized(
        e: Env,
        asset: Address,
        admin: Address,
        owner: Address,
        enabled: bool,
    ) -> bool {
        admin.require_auth();
        let status = StellarAssetClient::new(&e, &asset).try_set_authorized(&owner, &enabled);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_authorized(e: Env, asset: Address, owner: Address) -> Option<bool> {
        match StellarAssetClient::new(&e, &asset).try_authorized(&owner) {
            Ok(Ok(value)) => Some(value),
            _ => None,
        }
    }

    pub fn asset_maybe_mint(
        e: Env,
        asset: Address,
        admin: Address,
        to: Address,
        amount: i128,
    ) -> bool {
        admin.require_auth();
        let status = StellarAssetClient::new(&e, &asset).try_mint(&to, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_clawback(
        e: Env,
        asset: Address,
        admin: Address,
        from: Address,
        amount: i128,
    ) -> bool {
        admin.require_auth();
        let status = StellarAssetClient::new(&e, &asset).try_clawback(&from, &amount);
        matches!(status, Ok(Ok(())))
    }

    pub fn asset_maybe_trust(e: Env, asset: Address, owner: Address) -> bool {
        let status = StellarAssetClient::new(&e, &asset).try_trust(&owner);
        matches!(status, Ok(Ok(())))
    }
}
