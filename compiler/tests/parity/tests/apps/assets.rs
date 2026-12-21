use super::*;

#[test]
fn a_paid_invoice_can_never_debit_the_payer_twice() {
    let (p, [merchant, payer, asset]) = example("invoice", |g, wasm, _| {
        let merchant = Address::generate(&g.env);
        let payer = Address::generate(&g.env);
        let asset = funded(&g.env, &payer);
        g.register(&g.address.clone(), wasm, (&merchant, &asset));
        [merchant, payer, asset]
    });
    p.returns("create", (4u64, &payer, 70i128, 1010u64), ());
    p.returns("pay", (4u64,), ());
    p.rejects("pay", (4u64,));
    p.compare("get", (4u64,)).unwrap();
    p.rejects("cancel", (4u64,));
    let coin = token::TokenClient::new(p.env(), &asset);
    assert_eq!(coin.balance(&merchant), 70);
    assert_eq!(coin.balance(&payer), 99_930);
}

#[test]
fn an_invoice_expires_at_its_timestamp_even_without_a_new_transaction() {
    let (p, [payer]) = example("invoice", |g, wasm, _| {
        let merchant = Address::generate(&g.env);
        let payer = Address::generate(&g.env);
        let asset = funded(&g.env, &payer);
        g.register(&g.address.clone(), wasm, (&merchant, &asset));
        [payer]
    });
    p.returns("create", (1u64, &payer, 20i128, 1010u64), ());
    p.returns("create", (2u64, &payer, 20i128, 1010u64), ());
    p.returns("cancel", (2u64,), ());
    p.rejects("pay", (2u64,));
    let open = p.compare("get", (1u64,)).unwrap();
    advance(&p, 102, 1010);
    let expired = p.compare("get", (1u64,)).unwrap();
    assert_ne!(open, expired);
    p.rejects("pay", (1u64,));
    p.rejects("cancel", (1u64,));
}

fn collectible() -> (Pair, [Address; 3]) {
    example("collectible", |g, wasm, _| {
        let owner = Address::generate(&g.env);
        let artist = Address::generate(&g.env);
        let delegate = Address::generate(&g.env);
        let text = |s: &str| String::from_str(&g.env, s);
        g.register(
            &g.address.clone(),
            wasm,
            (
                text("ipfs://gallery/"),
                text("Gallery"),
                text("ART"),
                &owner,
            ),
        );
        [owner, artist, delegate]
    })
}

#[test]
fn transferring_and_burning_an_item_keeps_both_enumerations_dense() {
    let (p, [alice, bob, _]) = collectible();
    p.returns("name", (), String::from_str(p.env(), "Gallery"));
    p.returns("symbol", (), String::from_str(p.env(), "ART"));
    p.returns("mint_range", (&alice, 4u32), 0u32);
    p.rejects("mint_range", (&alice, 9u32));
    p.returns(
        "token_uri",
        (3u32,),
        String::from_str(p.env(), "ipfs://gallery/3"),
    );
    p.returns("transfer", (&alice, &bob, 1u32), ());
    p.returns("get_owner_token_id", (&alice, 1u32), 3u32);
    p.returns("get_owner_token_id", (&bob, 0u32), 1u32);
    p.returns("burn", (&bob, 1u32), ());
    p.returns("get_token_id", (1u32,), 3u32);
    p.returns("total_supply", (), 3u32);
    p.returns("balance", (&alice,), 3u32);
    p.returns("mint", (&alice,), 4u32);
}

#[test]
fn per_item_and_operator_authority_have_independent_lifetimes() {
    let (p, [alice, bob, broker]) = collectible();
    p.returns("mint", (&alice,), 0u32);
    p.rejects("transfer_from", (&broker, &alice, &bob, 0u32));
    p.returns("approve", (&alice, &broker, 0u32, 101u32), ());
    p.returns("get_approved", (0u32,), Some(broker.clone()));
    advance(&p, 102, 1010);
    p.returns("get_approved", (0u32,), None::<Address>);
    p.rejects("transfer_from", (&broker, &alice, &bob, 0u32));
    p.returns("approve", (&alice, &broker, 0u32, 120u32), ());
    p.returns("transfer_from", (&broker, &alice, &bob, 0u32), ());
    p.returns("owner_of", (0u32,), &bob);
    p.returns("get_approved", (0u32,), None::<Address>);
    p.rejects("burn_from", (&broker, &bob, 0u32));
    p.returns("approve_for_all", (&bob, &broker, 105u32), ());
    p.returns("is_approved_for_all", (&bob, &broker), true);
    p.returns("burn_from", (&broker, &bob, 0u32), ());
    p.returns("approve_for_all", (&bob, &broker, 0u32), ());
    p.returns("is_approved_for_all", (&bob, &broker), false);
}

#[test]
fn full_width_royalties_preserve_the_price_and_fall_back_after_removal() {
    let (p, [owner, artist, _]) = collectible();
    p.returns("set_default_royalty", (&owner, 300u32, &owner), ());
    p.returns("mint_with_royalty", (&owner, &artist, 500u32), 0u32);
    p.returns("royalty_info", (0u32, 101i128), (&artist, 5i128));
    p.rejects("set_token_royalty", (0u32, &owner, 10_001u32, &owner));
    p.returns("set_token_royalty", (0u32, &artist, 10_000u32, &owner), ());
    p.returns("royalty_info", (0u32, i128::MAX), (&artist, i128::MAX));
    p.returns("remove_token_royalty", (0u32, &owner), ());
    p.returns("royalty_info", (0u32, 399i128), (&owner, 11i128));
}

#[test]
fn revoking_a_different_approved_address_emits_the_original_delegate_once() {
    let (p, [alice, bob, delegate]) = collectible();
    p.returns("mint", (&alice,), 0u32);
    p.returns("approve", (&alice, &delegate, 0u32, 105u32), ());
    p.returns("approve", (&alice, &bob, 0u32, 0u32), ());
    p.returns("approve", (&alice, &bob, 0u32, 0u32), ());
    p.returns("get_approved", (0u32,), None::<Address>);
    p.rejects("transfer_from", (&delegate, &alice, &bob, 0u32));
    p.returns("owner_of", (0u32,), &alice);
}

#[test]
fn an_nft_self_transfer_keeps_both_slots_and_clears_approval() {
    let (p, [alice, bob, _]) = collectible();
    p.returns("mint", (&alice,), 0u32);
    p.returns("mint", (&alice,), 1u32);
    p.returns("approve", (&alice, &bob, 0u32, 105u32), ());
    p.returns("transfer", (&alice, &alice, 0u32), ());
    p.returns("get_approved", (0u32,), None::<Address>);
    p.returns("get_owner_token_id", (&alice, 0u32), 0u32);
    p.returns("get_owner_token_id", (&alice, 1u32), 1u32);
    p.returns("balance", (&alice,), 2u32);
}

#[test]
fn nft_deadlines_outside_the_host_window_are_rejected_without_a_grant() {
    let (p, [alice, bob, _]) = collectible();
    p.returns("mint", (&alice,), 0u32);
    p.rejects("approve", (&alice, &bob, 0u32, 99u32));
    p.rejects("approve", (&alice, &bob, 0u32, u32::MAX));
    p.rejects("approve_for_all", (&alice, &bob, u32::MAX));
    p.returns("get_approved", (0u32,), None::<Address>);
    p.returns("is_approved_for_all", (&alice, &bob), false);
}

#[test]
fn revocation_after_physical_expiry_produces_no_approval_event() {
    let (p, [alice, bob, broker]) = collectible();
    p.rust.env.ledger().set_min_temp_entry_ttl(2);
    p.rattle.env.ledger().set_min_temp_entry_ttl(2);
    p.returns("mint", (&alice,), 0u32);
    p.returns("approve", (&alice, &broker, 0u32, 105u32), ());
    advance(&p, 105, 1005);
    p.returns("get_approved", (0u32,), Some(broker));
    advance(&p, 106, 1006);
    p.returns("approve", (&alice, &bob, 0u32, 0u32), ());
    assert!(p.env().to_snapshot().events.0.is_empty());
    p.returns("get_approved", (0u32,), None::<Address>);
}
