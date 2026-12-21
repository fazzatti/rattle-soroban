//! Share pricing, authorization and rollback against the tokenized vault.
use super::*;
use soroban_sdk::{testutils::Ledger, token::TokenClient};

fn accounts(e: &Env) -> [Address; 3] {
    let owner = Address::generate(e);
    let broker = Address::generate(e);
    let underlying = asset(e, &owner);
    [owner, broker, underlying]
}

fn pool(e: &Env, offset: u32) -> (Pair<'_>, [Address; 3]) {
    let other = setup();
    let users = accounts(e);
    assert_eq!(users, accounts(&other));
    let init = (
        Text::from_str(e, "Vault Share"),
        Text::from_str(e, "VS"),
        &users[2],
        offset,
    );
    let pair = Pair::new(
        e,
        other,
        "fungible_vault_example",
        VAULT.as_slice(),
        init,
        25,
    );
    (pair, users)
}

fn donate(v: &Pair<'_>, asset: &Address, user: &Address, amount: i128) {
    TokenClient::new(v.e, asset).transfer(user, &v.native, &amount);
    let other_asset = other_address(&v.other, asset);
    TokenClient::new(&v.other, &other_asset).transfer(
        &other_address(&v.other, user),
        &v.target,
        &amount,
    );
}

#[test]
fn zero_inputs_round_trip_including_their_token_events() {
    let e = setup();
    let (mut v, [owner, broker, _]) = pool(&e, 0);
    v.expect("convert_to_shares", (0i128,), 0i128);
    v.expect("convert_to_assets", (0i128,), 0i128);
    v.expect("preview_mint", (0i128,), 0i128);
    v.expect("preview_withdraw", (0i128,), 0i128);
    v.expect("deposit", (0i128, &owner, &owner, &owner), 0i128);
    v.expect("mint", (0i128, &owner, &owner, &owner), 0i128);
    v.expect("transfer", (&owner, &broker, 0i128), ());
    v.expect("transfer_from", (&broker, &owner, &broker, 0i128), ());
    v.expect("withdraw", (0i128, &broker, &owner, &broker), 0i128);
    v.expect("redeem", (0i128, &broker, &owner, &broker), 0i128);
    v.expect("total_supply", (), 0i128);
    v.expect("total_assets", (), 0i128);
}

#[test]
fn negative_assets_shares_and_allowances_have_specific_errors() {
    let e = setup();
    let (mut v, [owner, broker, _]) = pool(&e, 0);
    v.fails("convert_to_shares", (-1i128,), 403);
    v.fails("preview_deposit", (i128::MIN,), 403);
    v.fails("preview_withdraw", (-1i128,), 403);
    v.fails("convert_to_assets", (-1i128,), 404);
    v.fails("preview_redeem", (i128::MIN,), 404);
    v.fails("preview_mint", (-1i128,), 404);
    v.fails("deposit", (-1i128, &owner, &owner, &owner), 403);
    v.fails("mint", (-1i128, &owner, &owner, &owner), 404);
    v.fails("withdraw", (-1i128, &owner, &owner, &owner), 403);
    v.fails("redeem", (-1i128, &owner, &owner, &owner), 404);
    v.fails("approve", (&owner, &broker, -1i128, 100u32), 103);
    v.fails("transfer", (&owner, &broker, -1i128), 103);
    v.fails("transfer_from", (&broker, &owner, &broker, -1i128), 103);
    v.expect("total_supply", (), 0i128);
}

#[test]
fn exceeding_each_public_limit_fails_before_settlement() {
    let e = setup();
    let (mut v, [owner, _, _]) = pool(&e, 0);
    v.fails("deposit", (i128::MAX, &owner, &owner, &owner), 405);
    v.fails("mint", (i128::MAX, &owner, &owner, &owner), 406);
    v.expect("deposit", (10i128, &owner, &owner, &owner), 10i128);
    v.fails("withdraw", (11i128, &owner, &owner, &owner), 407);
    v.fails("redeem", (11i128, &owner, &owner, &owner), 408);
    v.expect("max_redeem", (&owner,), 10i128);
    v.expect("total_assets", (), 10i128);
    v.expect("total_supply", (), 10i128);
}

#[test]
fn donation_changes_maximums_and_rejects_only_the_deposit_that_rounds_to_zero() {
    let e = setup();
    let (mut v, [owner, _, asset]) = pool(&e, 0);
    v.expect("deposit", (100i128, &owner, &owner, &owner), 100i128);
    donate(&v, &asset, &owner, 101);
    v.expect("max_deposit", (&owner,), i128::MAX);
    v.expect("max_mint", (&owner,), i128::MAX / 2);
    v.expect("max_withdraw", (&owner,), 200i128);
    v.expect("preview_deposit", (1i128,), 0i128);
    v.fails("deposit", (1i128, &owner, &owner, &owner), 411);
    v.expect("total_assets", (), 201i128);
    v.expect("preview_deposit", (2i128,), 1i128);
    v.expect("deposit", (2i128, &owner, &owner, &owner), 1i128);
    v.expect("total_supply", (), 101i128);
}

#[test]
fn a_subunit_share_balance_cannot_be_redeemed_for_nothing() {
    let e = setup();
    let (mut v, [owner, broker, _]) = pool(&e, 2);
    v.expect("decimals", (), 9u32);
    v.expect("deposit", (1i128, &owner, &owner, &owner), 100i128);
    v.expect("transfer", (&owner, &broker, 1i128), ());
    v.expect("balance", (&broker,), 1i128);
    v.expect("max_redeem", (&broker,), 0i128);
    v.expect("max_withdraw", (&broker,), 0i128);
    v.fails("redeem", (1i128, &broker, &broker, &broker), 408);
    v.expect("transfer", (&broker, &owner, 1i128), ());
    v.fails("redeem", (1i128, &owner, &owner, &owner), 412);
    v.expect("redeem", (100i128, &owner, &owner, &owner), 1i128);
}

#[test]
fn self_transfers_keep_the_balance_and_delegation_always_spends_allowance() {
    let e = setup();
    let (mut v, [owner, broker, _]) = pool(&e, 0);
    v.expect("deposit", (50i128, &owner, &owner, &owner), 50i128);
    v.expect("transfer", (&owner, &owner, 33i128), ());
    v.expect("balance", (&owner,), 50i128);
    v.fails("transfer_from", (&owner, &owner, &broker, 1i128), 101);
    v.expect("approve", (&owner, &owner, 33i128, 101u32), ());
    v.expect("transfer_from", (&owner, &owner, &owner, 11i128), ());
    v.expect("balance", (&owner,), 50i128);
    v.expect("allowance", (&owner, &owner), 22i128);
    v.fails("transfer", (&owner, &broker, 51i128), 100);
    v.expect("balance", (&broker,), 0i128);
}

#[test]
fn delegated_withdrawal_spends_shares_until_the_deadline_inclusive() {
    let e = setup();
    let (mut v, [owner, broker, _]) = pool(&e, 2);
    v.expect("deposit", (30i128, &owner, &owner, &owner), 3000i128);
    v.expect("approve", (&owner, &broker, 400i128, 101u32), ());
    v.fails("approve", (&owner, &broker, 1i128, 99u32), 102);
    v.fails("approve", (&owner, &broker, 0i128, u32::MAX), 102);
    e.ledger().set_sequence_number(101);
    v.other.ledger().set_sequence_number(101);
    v.expect("withdraw", (3i128, &broker, &owner, &broker), 300i128);
    v.expect("allowance", (&owner, &broker), 100i128);
    e.ledger().set_sequence_number(102);
    v.other.ledger().set_sequence_number(102);
    v.fails("redeem", (100i128, &broker, &owner, &broker), 101);
    v.expect("allowance", (&owner, &broker), 0i128);
    v.expect("total_assets", (), 27i128);
}

#[test]
fn wide_conversion_checks_overflow_after_division() {
    let e = setup();
    let (mut v, [owner, _, _]) = pool(&e, 10);
    let scale = 10_000_000_000i128;
    let limit = i128::MAX / scale;
    v.expect("convert_to_shares", (limit,), limit * scale);
    v.fails("convert_to_shares", (limit + 1,), 1500);
    v.expect("preview_mint", (i128::MAX,), limit + 1);
    v.expect("max_deposit", (&owner,), limit - 1);
    v.expect("max_mint", (&owner,), i128::MAX - scale);
}

#[test]
fn unsigned_vault_calls_cannot_start_or_settle_a_position() {
    let e = setup();
    let (mut v, [owner, broker, _]) = pool(&e, 1);
    v.expect("deposit", (100i128, &owner, &owner, &owner), 1000i128);
    v.expect("approve", (&owner, &broker, 250i128, 120u32), ());
    v.unsigned("deposit", (1i128, &owner, &owner, &owner));
    v.unsigned("mint", (10i128, &owner, &owner, &owner));
    v.unsigned("approve", (&owner, &broker, 240i128, 120u32));
    v.unsigned("transfer_from", (&broker, &owner, &broker, 1i128));
    v.unsigned("withdraw", (10i128, &broker, &owner, &broker));
    v.unsigned("redeem", (100i128, &broker, &owner, &broker));
    v.expect("balance", (&owner,), 1000i128);
    v.expect("allowance", (&owner, &broker), 250i128);
    v.expect("total_assets", (), 100i128);
}

#[test]
fn a_delegated_deposit_requires_the_correct_underlying_allowance() {
    let e = setup();
    let (mut v, [owner, broker, asset]) = pool(&e, 2);
    assert!(v
        .compare("deposit", (4i128, &broker, &owner, &broker))
        .is_err());
    v.expect("total_supply", (), 0i128);
    for host in [&e, &v.other] {
        let token = other_address(host, &asset);
        TokenClient::new(host, &token).approve(
            &other_address(host, &owner),
            &other_address(host, &broker),
            &7i128,
            &120u32,
        );
    }
    v.expect("deposit", (4i128, &broker, &owner, &broker), 400i128);
    v.expect("mint", (300i128, &broker, &owner, &broker), 3i128);
    assert!(v
        .compare("mint", (1i128, &broker, &owner, &broker))
        .is_err());
    v.expect("total_supply", (), 700i128);
    v.expect("balance", (&broker,), 700i128);
    v.expect("balance", (&owner,), 0i128);
    v.expect("total_assets", (), 7i128);
}

#[test]
fn share_balance_refreshes_the_lifetime_at_the_threshold() {
    let e = setup();
    let (mut v, [owner, _, _]) = pool(&e, 0);
    v.expect("deposit", (10i128, &owner, &owner, &owner), 10i128);
    v.expect("balance", (&owner,), 10i128);
    v.check_ttl("Shares", "Balance", &owner, 518_400);
    e.ledger().set_sequence_number(101);
    v.other.ledger().set_sequence_number(101);
    v.expect("balance", (&owner,), 10i128);
    v.check_ttl("Shares", "Balance", &owner, 518_399);
    e.ledger().set_sequence_number(17_379);
    v.other.ledger().set_sequence_number(17_379);
    v.expect("balance", (&owner,), 10i128);
    v.check_ttl("Shares", "Balance", &owner, 501_121);
    e.ledger().set_sequence_number(17_380);
    v.other.ledger().set_sequence_number(17_380);
    v.expect("balance", (&owner,), 10i128);
    v.check_ttl("Shares", "Balance", &owner, 518_400);
}

#[test]
fn mixed_history_preserves_share_supply_and_the_underlying_asset_balance() {
    for seed in 991..1007 {
        let e = setup();
        let offset = [0, 1, 3, 10][(seed % 4) as usize];
        let (mut pair, [alice, bob, asset]) = pool(&e, offset);
        let scale = 10i128.pow(offset);
        pair.expect("deposit", (137i128, &alice, &alice, &alice), 137 * scale);
        pair.expect("deposit", (41i128, &bob, &alice, &alice), 41 * scale);
        let mut history = History::new(seed);
        for step in 0..48 {
            let ledger = history.advance(&pair, step);
            let from = history.pick(&[&alice, &bob]);
            let to = history.pick(&[&alice, &bob]);
            let spender = history.pick(&[&alice, &bob]);
            let amount = history.pick(&[
                0i128,
                1,
                2,
                11,
                19,
                -1,
                10,
                16,
                20,
                80,
                100,
                1000,
                201 * scale,
                300,
                1i128 << 104,
                i128::MAX,
            ]);
            let until = history.deadline(ledger);
            let result = match history.index(25) {
                0 | 1 => pair.compare("deposit", (amount, to, &alice, &alice)),
                2 | 3 => pair.compare("mint", (amount, to, &alice, &alice)),
                4 | 5 => pair.compare("withdraw", (amount, to, from, spender)),
                6 | 7 => pair.compare("redeem", (amount, to, from, spender)),
                8 | 9 => pair.compare("transfer", (from, to, amount)),
                10 => pair.compare("preview_deposit", (amount,)),
                11 => pair.compare("preview_mint", (amount,)),
                12 | 13 => pair.compare("transfer_from", (spender, from, to, amount)),
                14 | 15 => pair.compare("approve", (from, spender, amount, until)),
                16 => pair.compare("preview_redeem", (amount,)),
                17 => pair.compare("preview_withdraw", (amount,)),
                18 => pair.compare("max_mint", (to,)),
                19 => pair.compare("max_withdraw", (from,)),
                20 => pair.compare("max_deposit", (to,)),
                21 => pair.compare("max_redeem", (from,)),
                22 => pair.compare("allowance", (from, spender)),
                23 => pair.compare("convert_to_assets", (amount,)),
                _ => {
                    donate(&pair, &asset, &alice, 3);
                    pair.compare("total_assets", ())
                }
            };
            history.record(result);
            if step % 16 == 15 {
                let mut issued = 0i128;
                for holder in [&alice, &bob] {
                    let balance =
                        i128::try_from(pair.compare("balance", (holder,)).unwrap()).unwrap();
                    assert!(balance >= 0);
                    issued += balance;
                }
                pair.expect("total_supply", (), issued);
                let assets = TokenClient::new(&e, &asset).balance(&pair.native);
                let context = &pair.other;
                let other_asset = other_address(context, &asset);
                assert_eq!(
                    TokenClient::new(context, &other_asset).balance(&pair.target),
                    assets
                );
                pair.expect("total_assets", (), assets);
            }
        }
        history.finish();
    }
}
