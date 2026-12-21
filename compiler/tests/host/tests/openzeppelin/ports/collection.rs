//! Edge cases against the pinned OpenZeppelin enumerable NFT.
use super::*;
use soroban_sdk::testutils::Ledger;

fn collection<'a>(e: &'a Env, prefix: &str) -> (Pair<'a>, [Address; 3]) {
    let other = setup();
    let users: [Address; 3] = std::array::from_fn(|_| Address::generate(e));
    assert_eq!(users, std::array::from_fn(|_| Address::generate(&other)));
    let init = (
        Text::from_str(e, prefix),
        Text::from_str(e, "Gallery"),
        Text::from_str(e, "ART"),
        &users[0],
    );
    let pair = Pair::new(
        e,
        other,
        "nft_enumerable_example",
        COLLECTIBLE.as_slice(),
        init,
        17,
    );
    (pair, users)
}

#[test]
fn self_transfer_clears_approval_without_reordering_owner_slots() {
    let e = setup();
    let (mut n, [owner, broker, _]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("mint", (&owner,), 1u32);
    n.expect("approve", (&owner, &broker, 0u32, 110u32), ());
    n.expect("transfer", (&owner, &owner, 0u32), ());
    n.expect("balance", (&owner,), 2u32);
    n.expect("get_owner_token_id", (&owner, 0u32), 0u32);
    n.expect("get_owner_token_id", (&owner, 1u32), 1u32);
    n.expect("get_approved", (0u32,), None::<Address>);
    n.fails("burn_from", (&broker, &owner, 0u32), 202);
}

#[test]
fn revocation_emits_the_existing_approval_only_once() {
    let e = setup();
    let (mut n, [owner, broker, other]) = collection(&e, "nft:");
    n.expect("mint", (&owner,), 0u32);
    n.expect("approve", (&owner, &broker, 0u32, 110u32), ());
    n.expect("approve", (&owner, &other, 0u32, 0u32), ());
    n.expect("approve", (&owner, &other, 0u32, 0u32), ());
    n.expect("get_approved", (0u32,), None::<Address>);
    n.fails("transfer_from", (&broker, &owner, &other, 0u32), 202);
    n.expect("owner_of", (0u32,), &owner);
}

#[test]
fn operator_can_grant_approval_until_the_last_live_ledger() {
    let e = setup();
    let (mut n, [owner, broker, other]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.fails("approve", (&broker, &other, 0u32, 101u32), 203);
    n.expect("approve_for_all", (&owner, &broker, 101u32), ());
    n.expect("approve", (&broker, &other, 0u32, 101u32), ());
    e.ledger().set_sequence_number(101);
    n.other.ledger().set_sequence_number(101);
    n.expect("get_approved", (0u32,), Some(other.clone()));
    n.expect("is_approved_for_all", (&owner, &broker), true);
    e.ledger().set_sequence_number(102);
    n.other.ledger().set_sequence_number(102);
    n.expect("get_approved", (0u32,), None::<Address>);
    n.expect("is_approved_for_all", (&owner, &broker), false);
    n.fails("approve", (&broker, &other, 0u32, 120u32), 203);
    n.fails("burn_from", (&other, &owner, 0u32), 202);
}

#[test]
fn approval_rejects_past_and_unrepresentable_deadlines_without_revoking() {
    let e = setup();
    let (mut n, [owner, broker, other]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("approve", (&owner, &broker, 0u32, 100u32), ());
    n.fails("approve", (&owner, &other, 0u32, 99u32), 204);
    n.fails("approve", (&owner, &other, 0u32, u32::MAX), 204);
    n.expect("get_approved", (0u32,), Some(broker.clone()));
    n.fails("approve_for_all", (&owner, &broker, 99u32), 204);
    n.fails("approve_for_all", (&owner, &broker, u32::MAX), 204);
    n.expect("is_approved_for_all", (&owner, &broker), false);
}

#[test]
fn nonexistent_tokens_and_invalid_positions_have_distinct_errors() {
    let e = setup();
    let (mut n, [owner, broker, other]) = collection(&e, "");
    n.fails("owner_of", (42u32,), 200);
    n.fails("get_approved", (42u32,), 200);
    n.fails("burn_from", (&broker, &owner, 42u32), 200);
    n.fails("transfer_from", (&broker, &owner, &other, 42u32), 200);
    n.fails("get_owner_token_id", (&owner, 0u32), 208);
    n.fails("get_token_id", (0u32,), 209);
    n.expect("mint", (&owner,), 0u32);
    n.fails("transfer", (&broker, &other, 0u32), 201);
    n.expect("owner_of", (0u32,), &owner);
}

#[test]
fn an_empty_uri_stays_empty_and_does_not_skip_the_existence_check() {
    let e = setup();
    let (mut n, [owner, _, _]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("token_uri", (0u32,), Text::from_str(&e, ""));
    n.expect("burn", (&owner, 0u32), ());
    n.fails("token_uri", (0u32,), 200);
}

#[test]
fn physically_expired_approval_cannot_emit_a_revocation() {
    let e = setup();
    let (mut n, [owner, broker, other]) = collection(&e, "test:");
    e.ledger().set_min_temp_entry_ttl(2);
    n.other.ledger().set_min_temp_entry_ttl(2);
    n.expect("mint", (&owner,), 0u32);
    n.expect("approve", (&owner, &broker, 0u32, 104u32), ());
    e.ledger().set_sequence_number(105);
    n.other.ledger().set_sequence_number(105);
    n.expect("get_approved", (0u32,), None::<Address>);
    n.expect("approve", (&owner, &other, 0u32, 0u32), ());
}

#[test]
fn unsigned_operations_preserve_every_owner_and_enumeration_slot() {
    let e = setup();
    let (mut n, [owner, broker, buyer]) = collection(&e, "ipfs://");
    n.expect("mint", (&owner,), 0u32);
    n.expect("approve", (&owner, &broker, 0u32, 110u32), ());
    n.unsigned("mint", (&owner,));
    n.unsigned("transfer", (&owner, &buyer, 0u32));
    n.unsigned("transfer_from", (&broker, &owner, &buyer, 0u32));
    n.unsigned("burn_from", (&broker, &owner, 0u32));
    n.unsigned("approve_for_all", (&owner, &buyer, 115u32));
    n.expect("owner_of", (0u32,), &owner);
    n.expect("get_approved", (0u32,), Some(broker));
    n.expect("get_owner_token_id", (&owner, 0u32), 0u32);
    n.expect("total_supply", (), 1u32);
}

#[test]
fn deleting_the_middle_token_tracks_owner_and_global_swap_indices() {
    let e = setup();
    let (mut n, [owner, broker, buyer]) = collection(&e, "ipfs://special/");
    n.expect("mint", (&owner,), 0u32);
    n.expect("mint", (&buyer,), 1u32);
    n.expect("mint", (&owner,), 2u32);
    n.expect("mint", (&owner,), 3u32);
    n.expect("approve_for_all", (&owner, &broker, 110u32), ());
    n.expect("burn_from", (&broker, &owner, 2u32), ());
    n.expect("get_token_id", (2u32,), 3u32);
    n.expect("get_owner_token_id", (&owner, 1u32), 3u32);
    n.expect("transfer_from", (&broker, &owner, &buyer, 3u32), ());
    n.expect("get_owner_token_id", (&buyer, 1u32), 3u32);
    n.expect("get_owner_token_id", (&owner, 0u32), 0u32);
    n.expect("burn", (&buyer, 1u32), ());
    n.expect("get_owner_token_id", (&buyer, 0u32), 3u32);
    n.expect("get_token_id", (1u32,), 3u32);
    n.expect("mint", (&buyer,), 4u32);
    n.expect("total_supply", (), 3u32);
    n.fails("get_approved", (1u32,), 200);
    n.fails("get_approved", (2u32,), 200);
}

#[test]
fn wrong_owner_and_missing_delegate_have_different_errors() {
    let e = setup();
    let (mut n, [owner, broker, other]) = collection(&e, "collection/");
    n.expect("mint", (&owner,), 0u32);
    n.fails("transfer", (&other, &owner, 0u32), 201);
    n.fails("transfer_from", (&broker, &owner, &other, 0u32), 202);
    n.fails("burn", (&other, 0u32), 201);
    n.fails("approve", (&other, &broker, 0u32, 109u32), 203);
    n.expect("approve", (&owner, &broker, 0u32, 109u32), ());
    n.fails("transfer_from", (&broker, &other, &owner, 0u32), 201);
    n.expect("owner_of", (0u32,), &owner);
    n.expect("get_approved", (0u32,), Some(broker));
}

#[test]
fn a_short_deadline_can_expire_before_the_temporary_ledger_entry() {
    let e = setup();
    let (mut n, [owner, broker, other]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("approve", (&owner, &broker, 0u32, 102u32), ());
    e.ledger().set_sequence_number(103);
    n.other.ledger().set_sequence_number(103);
    n.expect("get_approved", (0u32,), None::<Address>);
    n.expect("approve", (&owner, &other, 0u32, 0u32), ());
    assert_eq!(e.to_snapshot().events.0.len(), 1);
}

#[test]
fn querying_ownership_refreshes_the_owner_lifetime() {
    let e = setup();
    let (mut n, [owner, _, _]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("owner_of", (0u32,), &owner);
    n.check_ttl("Owner", "Owner", 0u32, 518_400);
}

#[test]
fn querying_an_nft_balance_refreshes_the_count_lifetime() {
    let e = setup();
    let (mut n, [owner, _, _]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("balance", (&owner,), 1u32);
    n.check_ttl("Count", "Balance", &owner, 518_400);
}

#[test]
fn enumerating_a_token_refreshes_its_index_lifetime() {
    let e = setup();
    let (mut n, [owner, _, _]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("get_token_id", (0u32,), 0u32);
    n.check_ttl("GlobalTokens", "GlobalTokens", 0u32, 518_400);
}

#[test]
fn the_uri_check_refreshes_ownership_even_with_an_empty_prefix() {
    let e = setup();
    let (mut n, [owner, _, _]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("token_uri", (0u32,), Text::from_str(&e, ""));
    n.check_ttl("Owner", "Owner", 0u32, 518_400);
}

#[test]
fn querying_an_unapproved_token_also_refreshes_ownership() {
    let e = setup();
    let (mut n, [owner, _, _]) = collection(&e, "");
    n.expect("mint", (&owner,), 0u32);
    n.expect("get_approved", (0u32,), None::<Address>);
    n.check_ttl("Owner", "Owner", 0u32, 518_400);
}

#[test]
fn mixed_history_keeps_owner_and_global_indexes_in_agreement() {
    for seed in 876..892 {
        let e = setup();
        let (mut pair, [alice, bob, carol]) = collection(&e, "id:");
        let users = [&alice, &bob, &carol];
        pair.expect("mint", (&alice,), 0u32);
        pair.expect("mint", (&bob,), 1u32);
        pair.expect("mint", (&alice,), 2u32);
        let mut history = History::new(seed);
        for step in 0..48 {
            let ledger = history.advance(&pair, step);
            let from = history.pick(&users);
            let to = history.pick(&users);
            let spender = history.pick(&users);
            let id = history.index(5) as u32;
            let until = history.deadline(ledger);
            let result = match history.index(21) {
                0 => pair.compare("mint", (to,)),
                1 => pair.compare("burn", (from, id)),
                2 => pair.compare("burn_from", (spender, from, id)),
                3..=5 => pair.compare("approve_for_all", (from, spender, until)),
                6 => pair.compare("get_approved", (id,)),
                7..=9 => pair.compare("transfer", (from, to, id)),
                10 => pair.compare("is_approved_for_all", (from, spender)),
                11 => pair.compare("owner_of", (id,)),
                12 | 13 => pair.compare("transfer_from", (spender, from, to, id)),
                14..=17 => pair.compare("approve", (from, spender, id, until)),
                18 => pair.compare("token_uri", (id,)),
                19 => pair.compare("get_token_id", (id,)),
                _ => pair.compare("get_owner_token_id", (from, id)),
            };
            history.record(result);
            if step % 16 == 15 {
                let mut by_owner = BTreeSet::new();
                for holder in users {
                    let balance =
                        u32::try_from(pair.compare("balance", (holder,)).unwrap()).unwrap();
                    for index in 0..balance {
                        let entry = pair.compare("get_owner_token_id", (holder, index)).unwrap();
                        let token_id = u32::try_from(entry).unwrap();
                        assert!(
                            by_owner.insert(token_id),
                            "duplicate owned token {token_id}"
                        );
                        pair.expect("owner_of", (token_id,), holder);
                    }
                }
                let supply = by_owner.len() as u32;
                pair.expect("total_supply", (), supply);
                for index in 0..supply {
                    let global = pair.compare("get_token_id", (index,)).unwrap();
                    assert!(by_owner.remove(&u32::try_from(global).unwrap()));
                }
                assert!(by_owner.is_empty());
            }
        }
        history.finish();
    }
}
