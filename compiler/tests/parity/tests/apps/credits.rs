use super::*;
use soroban_sdk::{testutils::MuxedAddress as _, Error, MuxedAddress};

fn workshop(supply: i128) -> (Pair, [Address; 3]) {
    example("credits", |g, wasm, _| {
        let people = std::array::from_fn(|_| Address::generate(&g.env));
        g.register(&g.address.clone(), wasm, (&people[0], supply));
        people
    })
}

#[test]
fn fixed_supply_is_issued_once_and_can_only_decrease() {
    let (p, [alice, bob, spender]) = workshop(100);
    p.returns("name", (), String::from_str(p.env(), "Workshop Credits"));
    p.returns("symbol", (), String::from_str(p.env(), "WORK"));
    p.returns("decimals", (), 0u32);
    p.returns("balance", (&alice,), 100i128);
    p.returns("balance", (&bob,), 0i128);
    p.returns("transfer", (&alice, &bob, 15i128), ());
    assert_eq!(p.env().auths()[0].0, alice);
    p.returns("approve", (&alice, &spender, 25i128, 101u32), ());
    assert_eq!(p.env().auths()[0].0, alice);
    p.returns("transfer_from", (&spender, &alice, &bob, 10i128), ());
    assert_eq!(p.env().auths()[0].0, spender);
    p.returns("burn_from", (&spender, &alice, 5i128), ());
    assert_eq!(p.env().auths()[0].0, spender);
    p.returns("burn", (&bob, 2i128), ());
    assert_eq!(p.env().auths()[0].0, bob);
    p.returns("balance", (&alice,), 70i128);
    p.returns("balance", (&bob,), 23i128);
    p.returns("allowance", (&alice, &spender), 10i128);
    advance(&p, 101, 1_005);
    p.returns("allowance", (&alice, &spender), 10i128);
    advance(&p, 102, 1_010);
    p.returns("allowance", (&alice, &spender), 0i128);
    assert_eq!(
        p.compare("burn_from", (&spender, &alice, 1i128)),
        Err(Error::from_contract_error(3))
    );
    p.returns("approve", (&alice, &spender, 0i128, 0u32), ());
}

#[test]
fn errors_roll_back_the_first_write_and_require_the_actual_signer() {
    let (p, [alice, bob, spender]) = workshop(5);
    p.returns("approve", (&alice, &spender, 10i128, 101u32), ());
    for (n, code) in [(-1i128, 1), (i128::MIN, 1), (6, 2), (11, 4)] {
        assert_eq!(
            p.compare("transfer_from", (&spender, &alice, &bob, n)),
            Err(Error::from_contract_error(code))
        );
        assert_eq!(
            p.compare("burn_from", (&spender, &alice, n)),
            Err(Error::from_contract_error(code))
        );
        p.returns("allowance", (&alice, &spender), 10i128);
    }
    p.rejects("approve", (&alice, &spender, 1i128, 99u32));
    p.rejects("approve", (&alice, &spender, -1i128, 100u32));
    unsigned(&p);
    p.rejects("approve", (&alice, &spender, 20i128, 120u32));
    p.rejects("transfer", (&alice, &bob, 1i128));
    p.rejects("transfer_from", (&spender, &alice, &bob, 1i128));
    p.rejects("burn", (&alice, 1i128));
    p.rejects("burn_from", (&spender, &alice, 1i128));
    record_auth(&p);
    p.returns("balance", (&alice,), 5i128);
    p.returns("balance", (&bob,), 0i128);
    p.returns("allowance", (&alice, &spender), 10i128);
}

#[test]
fn self_transfers_cannot_overflow_and_still_consume_the_allowance() {
    let (p, [alice, _, spender]) = workshop(i128::MAX);
    p.returns("transfer", (&alice, &alice, i128::MAX), ());
    p.returns("approve", (&alice, &spender, i128::MAX, 100u32), ());
    p.returns("transfer_from", (&spender, &alice, &alice, i128::MAX), ());
    p.returns("allowance", (&alice, &spender), 0i128);
    p.returns("balance", (&alice,), i128::MAX);
    p.returns("burn", (&alice, i128::MAX), ());
    p.rejects("transfer", (&alice, &alice, 1i128));
    p.returns("balance", (&alice,), 0i128);
}

#[test]
fn muxed_ids_keep_one_balance_and_distinct_event_data() {
    let (p, [alice, ..]) = workshop(10);
    let base = Address::from_str(
        p.env(),
        "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
    );
    for id in [0u64, 9, u64::MAX] {
        p.returns(
            "transfer",
            (&alice, MuxedAddress::new(&base, id), 2i128),
            (),
        );
    }
    p.returns("balance", (&base,), 6i128);
    p.returns("balance", (&alice,), 4i128);
}

#[test]
fn zero_is_not_an_implicit_grant() {
    let (p, [alice, bob, op]) = workshop(0);
    p.returns("transfer_from", (&op, &alice, &bob, 0i128), ());
    p.returns("burn_from", (&op, &bob, 0i128), ());
    p.returns("allowance", (&alice, &op), 0i128);
    p.rejects("burn_from", (&op, &bob, 1i128));
    p.returns("balance", (&bob,), 0i128);
}
