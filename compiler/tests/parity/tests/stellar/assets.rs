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

mod swap;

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

#[test]
fn a_claimant_can_take_the_entire_balance_once_at_either_boundary() {
    for (kind, start, invalid) in [("Before", 1000u64, 1001u64), ("After", 1001, 1000)] {
        let p = Pair::new("timelock");
        record_auth(&p);
        let setup = |e: &Env| {
            let owner = Address::generate(e);
            [
                owner.clone(),
                Address::generate(e),
                Address::generate(e),
                asset(e, &owner, 500),
            ]
        };
        let ids = setup(p.env());
        assert_eq!(ids, setup(&p.rattle.env));
        let [owner, to, other, token] = &ids;
        let e = p.env();
        let time: Map<Symbol, Val> = map![
            e,
            (
                symbol_short!("kind"),
                vec![e, Symbol::new(e, kind)].into_val(e)
            ),
            (symbol_short!("timestamp"), start.into_val(e))
        ];
        let recipients = vec![e, to.clone()];
        let args = (owner, token, 75i128, &recipients, &time);
        let too_many =
            soroban_sdk::Vec::from_array(e, std::array::from_fn::<_, 11, _>(|_| to.clone()));
        p.rejects("deposit", (owner, token, 75i128, too_many, &time));
        p.returns("deposit", args, ());
        p.rejects("deposit", args);
        for (stamp, valid) in [(invalid, false), (start, true)] {
            for g in [&p.rust, &p.rattle] {
                g.env.ledger().set_timestamp(stamp);
            }
            if valid {
                p.rejects("claim", (other,));
                p.returns("claim", (to,), ());
            }
            p.rejects("claim", (to,));
        }
        let balances = TokenClient::new(e, token);
        assert_eq!((balances.balance(owner), balances.balance(to)), (425, 75));
        assert_eq!(balances.balance(&p.rust.address), 0);
    }
}

#[test]
fn a_failed_match_does_not_consume_the_rest_of_the_swap_batch() {
    let (p, [a, b, x, y]) = two_assets("atomic_multiswap");
    let bytes = std::fs::read(super::artifacts().join("rust/reference_atomic_swap.wasm")).unwrap();
    for g in [&p.rust, &p.rattle] {
        g.env.mock_all_auths_allowing_non_root_auth();
    }
    let e = p.env();
    let swap = e.register(bytes.as_slice(), ());
    let other = p.rattle.env.register(bytes.as_slice(), ());
    assert_eq!(ScAddress::from(&swap), ScAddress::from(&other));
    let spec = |who: &Address, amount: i128, min: i128| -> Map<Symbol, Val> {
        map![
            e,
            (symbol_short!("address"), who.into_val(e)),
            (symbol_short!("amount"), amount.into_val(e)),
            (symbol_short!("min_recv"), min.into_val(e))
        ]
    };
    let left = vec![e, spec(&a, 70, 80), spec(&a, 70, 80)];
    let right = vec![e, spec(&b, 10, 60), spec(&b, 1001, 60), spec(&b, 90, 60)];
    p.returns("multi_swap", (&swap, &x, &y, &left, &right), ());
    let xc = TokenClient::new(e, &x);
    let yc = TokenClient::new(e, &y);
    assert_eq!((xc.balance(&a), xc.balance(&b)), (940, 60));
    assert_eq!((yc.balance(&a), yc.balance(&b)), (80, 920));
}

#[test]
fn a_two_leaf_distribution_uses_sorted_hashes_and_spends_each_index_once() {
    use soroban_sdk::{xdr::ToXdr, Bytes, BytesN};
    let (p, (token, left, right, hashes)) = deploy("merkle_distribution", |g, wasm| {
        let e = &g.env;
        let source = Address::generate(e);
        let left = Address::generate(e);
        let right = Address::generate(e);
        e.mock_all_auths_allowing_non_root_auth();
        let token = asset(e, &source, 1000);
        let leaf = |index: u32, receiver: &Address, amount: i128| {
            let data: Map<Symbol, Val> = map![
                e,
                (symbol_short!("index"), index.into_val(e)),
                (symbol_short!("address"), receiver.into_val(e)),
                (symbol_short!("amount"), amount.into_val(e))
            ];
            e.crypto().sha256(&data.to_xdr(e)).to_array()
        };
        let leaves = [leaf(0, &left, 200), leaf(1, &right, 350)];
        let mut sorted = leaves;
        sorted.sort();
        let root = e
            .crypto()
            .sha256(&Bytes::from_slice(e, &sorted.concat()))
            .to_bytes();
        g.register(
            &g.address.clone(),
            wasm,
            (root, token.clone(), 550i128, source),
        );
        (token, left, right, leaves)
    });
    let e = p.env();
    let client = TokenClient::new(e, &token);
    for (i, address, amount) in [(0u32, &left, 200i128), (1, &right, 350)] {
        let proof = vec![e, BytesN::from_array(e, &hashes[(1 - i) as usize])];
        assert_eq!(
            p.compare("claim", (i, address, amount + 1, &proof)),
            Err(Error::from_contract_error(2))
        );
        p.returns("claim", (i, address, amount, &proof), ());
        assert_eq!(
            p.compare("claim", (i, address, amount, &proof)),
            Err(Error::from_contract_error(1))
        );
    }
    assert_eq!((client.balance(&left), client.balance(&right)), (200, 350));
    assert_eq!(client.balance(&p.rust.address), 0);
}

#[test]
fn pool_shares_use_the_integer_root_then_track_reserves_across_both_swap_directions() {
    let (p, (owner, a, b)) = deploy("liquidity_pool", |g, wasm| {
        let e = &g.env;
        e.mock_all_auths();
        let owner = Address::generate(e);
        let mut assets = [asset(e, &owner, 1_000_000), asset(e, &owner, 1_000_000)];
        assets.sort();
        let [a, b] = assets;
        g.register(&g.address.clone(), wasm, (&a, &b));
        g.env.set_auths(&[]);
        (owner, a, b)
    });
    p.returns("get_rsrvs", (), (0i128, 0i128));
    p.returns("balance_shares", (&owner,), 0i128);
    let first = (&owner, 10_000i128, 0i128, 40_000i128, 0i128);
    p.rejects("deposit", first);
    record_auth(&p);
    p.rejects("deposit", (&owner, 0i128, 0i128, 1i128, 0i128));
    p.returns("deposit", first, ());
    p.returns("balance_shares", (&owner,), 20_000i128);
    p.returns("get_rsrvs", (), (10_000i128, 40_000i128));
    p.rejects("deposit", (&owner, 100i128, 0i128, 500i128, 401i128));
    p.returns("deposit", (&owner, 100i128, 0i128, 500i128, 400i128), ());
    let (mut x, mut y) = (10_100i128, 40_400i128);
    p.returns("get_rsrvs", (), (x, y));
    p.returns("balance_shares", (&owner,), 20_200i128);
    for buy_a in [true, false] {
        let (sell, buy) = if buy_a {
            (&mut y, &mut x)
        } else {
            (&mut x, &mut y)
        };
        let amount = 98i128;
        let required = *sell * amount * 1000 / ((*buy - amount) * 997) + 1;
        p.rejects("swap", (&owner, buy_a, amount, required - 1));
        p.returns("swap", (&owner, buy_a, amount, required), ());
        *sell += required;
        *buy -= amount;
        p.returns("get_rsrvs", (), (x, y));
    }
    p.rejects("withdraw", (&owner, 20_201i128, 0i128, 0i128));
    p.rejects("withdraw", (&owner, 20_200i128, x, y + 1));
    p.returns("withdraw", (&owner, 20_200i128, x, y), (x, y));
    p.returns("get_rsrvs", (), (0i128, 0i128));
    p.returns("balance_shares", (&owner,), 0i128);
    for asset in [&a, &b] {
        let client = TokenClient::new(p.env(), asset);
        assert_eq!(client.balance(&owner), 1_000_000);
        assert_eq!(client.balance(&p.rust.address), 0);
    }
}

#[test]
fn token_tools_keep_metadata_allowances_and_admin_events_consistent() {
    use soroban_sdk::{testutils::MuxedAddress as _, MuxedAddress, String};
    let (p, [admin, alice, bob, spender]) = deploy("token", |g, wasm| {
        let people: [Address; 4] = std::array::from_fn(|_| Address::generate(&g.env));
        let name = String::from_str(&g.env, "Field Notes");
        let symbol = String::from_str(&g.env, "NOTE");
        g.register(&g.address.clone(), wasm, (&people[0], 2u32, name, symbol));
        people
    });
    let e = p.env();
    p.returns("name", (), String::from_str(e, "Field Notes"));
    p.returns("symbol", (), String::from_str(e, "NOTE"));
    p.returns("decimals", (), 2u32);
    p.rejects("mint", (&alice, 100i128));
    record_auth(&p);
    p.rejects("mint", (&alice, -1i128));
    p.returns("mint", (&alice, 100i128), ());
    assert_eq!(e.auths()[0].0, admin);
    p.returns("balance", (&alice,), 100i128);
    p.returns("approve", (&alice, &spender, 25i128, 105u32), ());
    p.returns("allowance", (&alice, &spender), 25i128);
    p.rejects("approve", (&alice, &spender, 1i128, 99u32));
    p.rejects("transfer_from", (&spender, &alice, &bob, 26i128));
    p.returns("transfer_from", (&spender, &alice, &bob, 15i128), ());
    p.returns("burn_from", (&spender, &alice, 5i128), ());
    p.returns("allowance", (&alice, &spender), 5i128);
    p.returns("transfer", (&alice, &bob, 10i128), ());
    p.returns("burn", (&bob, 3i128), ());
    p.rejects("burn", (&bob, 23i128));
    p.returns("balance", (&bob,), 22i128);
    let base = Address::from_str(
        e,
        "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
    );
    p.returns(
        "transfer",
        (&alice, MuxedAddress::new(&base, u64::MAX), 15i128),
        (),
    );
    p.returns("balance", (&base,), 15i128);
    p.returns("balance", (&alice,), 55i128);
    p.returns("set_admin", (&spender,), ());
    assert_eq!(e.auths()[0].0, admin);
    p.returns("mint", (&bob, 8i128), ());
    assert_eq!(e.auths()[0].0, spender);
    p.returns("balance", (&bob,), 30i128);
    for g in [&p.rust, &p.rattle] {
        g.env.ledger().set_sequence_number(106);
    }
    p.returns("allowance", (&alice, &spender), 0i128);
}
