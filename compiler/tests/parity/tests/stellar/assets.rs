//! Asset examples use Stellar's native asset contracts as independent
//! callees. Assert concrete balances in addition to matching both ledgers.
use super::{asset, deploy, record_auth, Pair};
use soroban_sdk::{
    map, symbol_short,
    testutils::{Address as _, Ledger},
    token::TokenClient,
    vec,
    xdr::ScAddress,
    Address, Env, Error, IntoVal, Map, Symbol, TryFromVal, Val,
};

fn two_assets(name: &'static str) -> (Pair, [Address; 4]) {
    fn setup(e: &Env) -> [Address; 4] {
        let seller = Address::generate(e);
        let buyer = Address::generate(e);
        let sell = asset(e, &seller, 1000);
        let buy = asset(e, &buyer, 1000);
        [seller, buyer, sell, buy]
    }
    let p = Pair::new(name);
    record_auth(&p);
    let accounts = setup(p.env());
    assert_eq!(accounts, setup(&p.rattle.env));
    (p, accounts)
}

#[test]
fn atomic_swap_returns_both_overpayments_to_the_right_owner() {
    let (p, [a, b, x, y]) = two_assets("atomic_swap");
    p.returns("swap", (&a, &b, &x, &y, 70i128, 80i128, 90i128, 60i128), ());
    let xc = TokenClient::new(p.env(), &x);
    let yc = TokenClient::new(p.env(), &y);
    assert_eq!((xc.balance(&a), xc.balance(&b)), (940, 60));
    assert_eq!((yc.balance(&a), yc.balance(&b)), (80, 920));
}

#[test]
fn incompatible_prices_reject_the_swap_before_any_transfer() {
    let (p, [a, b, x, y]) = two_assets("atomic_swap");
    p.rejects("swap", (&a, &b, &x, &y, 70i128, 110i128, 90i128, 60i128));
    assert_eq!(TokenClient::new(p.env(), &x).balance(&a), 1000);
    assert_eq!(TokenClient::new(p.env(), &y).balance(&b), 1000);
}

#[test]
fn failing_the_second_leg_rolls_back_the_first_transfer() {
    let (p, [a, b, x, y]) = two_assets("atomic_swap");
    p.rejects("swap", (&a, &b, &x, &y, 70i128, 80i128, 1001i128, 60i128));
    assert_eq!(TokenClient::new(p.env(), &x).balance(&a), 1000);
    assert_eq!(TokenClient::new(p.env(), &x).balance(&b), 0);
}

fn offer() -> (Pair, [Address; 4]) {
    let (p, [a, b, x, y]) = two_assets("single_offer");
    p.returns("create", (&a, &x, &y, 3u32, 2u32), ());
    for g in [&p.rust, &p.rattle] {
        let to_local = |x: &Address| Address::try_from_val(&g.env, &ScAddress::from(x)).unwrap();
        TokenClient::new(&g.env, &to_local(&x)).transfer(&to_local(&a), &g.address, &100i128);
    }
    (p, [a, b, x, y])
}

#[test]
fn changing_an_offer_updates_only_the_two_price_fields() {
    let (p, [seller, _, x, y]) = offer();
    p.rejects("updt_price", (0u32, 4u32));
    p.returns("updt_price", (7u32, 4u32), ());
    let e = p.env();
    let mut row: Map<Symbol, Val> = Map::new(e);
    row.set(symbol_short!("seller"), seller.into_val(e));
    row.set(Symbol::new(e, "sell_token"), x.into_val(e));
    row.set(symbol_short!("buy_token"), y.into_val(e));
    row.set(Symbol::new(e, "sell_price"), 7u32.into_val(e));
    row.set(symbol_short!("buy_price"), 4u32.into_val(e));
    p.returns("get_offer", (), row);
}

#[test]
fn offer_execution_rounds_down_and_the_seller_can_withdraw_the_rest() {
    let (p, [seller, buyer, x, y]) = offer();
    p.rejects("trade", (&buyer, 7i128, 11i128));
    p.returns("trade", (&buyer, 7i128, 10i128), ());
    p.returns("withdraw", (&x, 90i128), ());
    let sell = TokenClient::new(p.env(), &x);
    let buy = TokenClient::new(p.env(), &y);
    assert_eq!((sell.balance(&seller), sell.balance(&buyer)), (990, 10));
    assert_eq!((buy.balance(&seller), buy.balance(&buyer)), (7, 993));
}

#[test]
fn an_overflow_in_the_optimized_unwrap_rejects_the_trade() {
    let (p, [_, buyer, _, y]) = offer();
    p.rejects("trade", (&buyer, i128::MAX, 0i128));
    assert_eq!(TokenClient::new(p.env(), &y).balance(&buyer), 1000);
}

fn locked() -> (Pair, [Address; 3]) {
    let p = Pair::new("fuzzing");
    record_auth(&p);
    fn setup(e: &Env) -> [Address; 3] {
        let owner = Address::generate(e);
        let claimant = Address::generate(e);
        [owner.clone(), claimant, asset(e, &owner, 500)]
    }
    let ids = setup(p.env());
    assert_eq!(ids, setup(&p.rattle.env));
    let [owner, claimant, token] = &ids;
    let e = p.env();
    let deadline: Map<Symbol, Val> = map![
        e,
        (
            symbol_short!("kind"),
            vec![e, symbol_short!("After")].into_val(e)
        ),
        (symbol_short!("timestamp"), 1001u64.into_val(e))
    ];
    p.returns(
        "deposit",
        (owner, token, 75i128, vec![e, claimant.clone()], deadline),
        (),
    );
    (p, ids)
}

#[test]
fn a_time_lock_is_claimable_at_the_inclusive_boundary() {
    let (p, [_, to, token]) = locked();
    p.rejects("claim", (&to, 1i128));
    p.env().ledger().set_timestamp(1001);
    p.rattle.env.ledger().set_timestamp(1001);
    p.returns("claim", (&to, 25i128), ());
    p.rejects("claim", (&to, 51i128));
    p.returns("claim", (&to, 50i128), ());
    p.rejects("claim", (&to, 1i128));
    assert_eq!(TokenClient::new(p.env(), &token).balance(&to), 75);
}

#[test]
fn the_depositor_cannot_claim_for_another_account() {
    let (p, [owner, _, token]) = locked();
    p.env().ledger().set_timestamp(1002);
    p.rattle.env.ledger().set_timestamp(1002);
    p.rejects("claim", (&owner, 75i128));
    assert_eq!(TokenClient::new(p.env(), &token).balance(&owner), 425);
}

fn lock() -> (Pair, [Address; 4]) {
    let (p, ids) = deploy("mint_lock", |g, wasm| {
        let e = &g.env;
        let admin = Address::generate(e);
        let signer = Address::generate(e);
        let recipient = Address::generate(e);
        let id = e
            .register_stellar_asset_contract_v2(g.address.clone())
            .address();
        g.register(&g.address.clone(), wasm, (admin.clone(),));
        [admin, signer, recipient, id]
    });
    record_auth(&p);
    (p, ids)
}

#[test]
fn replacing_the_mint_admin_changes_the_stored_address() {
    let (p, [admin, new, ..]) = lock();
    p.returns("admin", (), &admin);
    p.returns("set_admin", (&new,), ());
    p.returns("admin", (), &new);
}

#[test]
fn a_missing_minter_returns_before_the_token_call() {
    let (p, [_, who, to, token]) = lock();
    assert_eq!(
        p.compare("mint", (&token, &who, &to, 1i128)),
        Err(Error::from_contract_error(1))
    );
    assert_eq!(TokenClient::new(p.env(), &token).balance(&to), 0);
}

#[test]
fn the_mint_limit_resets_at_the_next_epoch() {
    let (p, [_, who, to, token]) = lock();
    let e = p.env();
    let config: Map<Symbol, Val> = map![
        e,
        (symbol_short!("limit"), 50i128.into_val(e)),
        (Symbol::new(e, "epoch_length"), 20u32.into_val(e))
    ];
    let used = Symbol::new(e, "consumed_limit");
    p.returns("set_minter", (&token, &who, &config), ());
    p.returns(
        "minter",
        (&token, &who),
        (&config, 5u32, map![e, (used.clone(), 0i128)]),
    );
    p.returns("mint", (&token, &who, &to, 50i128), ());
    assert_eq!(
        p.compare("mint", (&token, &who, &to, 1i128)),
        Err(Error::from_contract_error(2))
    );
    p.returns(
        "minter",
        (&token, &who),
        (&config, 5u32, map![e, (used.clone(), 50i128)]),
    );
    e.ledger().set_sequence_number(120);
    p.rattle.env.ledger().set_sequence_number(120);
    p.returns(
        "minter",
        (&token, &who),
        (&config, 6u32, map![e, (used, 0i128)]),
    );
    p.returns("mint", (&token, &who, &to, 3i128), ());
    assert_eq!(TokenClient::new(e, &token).balance(&to), 53);
}
