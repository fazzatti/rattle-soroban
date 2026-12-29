use super::*;

mod rwa;

fn vault() -> (Pair, [Address; 3]) {
    example("vault", |g, wasm, _| {
        let user = Address::generate(&g.env);
        let bob = Address::generate(&g.env);
        let asset = funded(&g.env, &user);
        let name = String::from_str(&g.env, "Testnet Vault Share");
        let symbol = String::from_str(&g.env, "TVS");
        g.register(&g.address.clone(), wasm, (name, symbol, &asset, 0u32));
        [asset, user, bob]
    })
}

#[test]
fn deposit_records_both_user_authorization_and_token_transfer() {
    let (p, [asset, user, _]) = vault();
    p.returns("query_asset", (), &asset);
    p.returns("name", (), String::from_str(p.env(), "Testnet Vault Share"));
    p.returns("symbol", (), String::from_str(p.env(), "TVS"));
    p.returns("decimals", (), 7u32);
    p.returns("deposit", (5000i128, &user, &user, &user), 5000i128);
    assert_eq!(p.env().auths()[0].0, user);
    assert_eq!(p.env().auths()[0].1.sub_invocations.len(), 1);
    p.returns("total_assets", (), 5_000i128);
    p.returns("total_supply", (), 5_000i128);
    p.returns("balance", (&user,), 5_000i128);
    assert_eq!(
        token::TokenClient::new(p.env(), &asset).balance(&user),
        95_000
    );
}

#[test]
fn an_unsigned_deposit_cannot_issue_shares() {
    let (p, [_, user, _]) = vault();
    unsigned(&p);
    p.rejects("deposit", (50i128, &user, &user, &user));
    p.returns("balance", (&user,), 0i128);
    p.returns("total_assets", (), 0i128);
}

#[test]
fn a_failed_token_transfer_reverts_the_share_ledger() {
    let (p, [_, user, _]) = vault();
    p.rejects("deposit", (100_001i128, &user, &user, &user));
    p.returns("total_supply", (), 0i128);
    p.returns("total_assets", (), 0i128);
    p.rejects("deposit", (1_000i128, &user, &p.rust.address, &user));
}

#[test]
fn a_donation_changes_the_price_and_each_preview_rounds_in_the_correct_direction() {
    let (p, [asset, user, _]) = vault();
    p.returns("deposit", (99i128, &user, &user, &user), 99i128);
    for guest in [&p.rust, &p.rattle] {
        token::TokenClient::new(&guest.env, &local(guest, &asset)).transfer(
            &local(guest, &user),
            &guest.address,
            &50,
        );
    }
    p.returns("convert_to_shares", (2i128,), 1i128);
    p.returns("convert_to_assets", (1i128,), 1i128);
    p.returns("preview_deposit", (2i128,), 1i128);
    p.returns("preview_mint", (1i128,), 2i128);
    p.returns("preview_withdraw", (2i128,), 2i128);
    p.returns("preview_redeem", (1i128,), 1i128);
    p.returns("mint", (1i128, &user, &user, &user), 2i128);
    p.returns("total_supply", (), 100i128);
    p.returns("total_assets", (), 151i128);
}

#[test]
fn a_delegated_deposit_consumes_the_underlying_allowance_once() {
    let (p, [asset, user, bob]) = vault();
    for guest in [&p.rust, &p.rattle] {
        token::TokenClient::new(&guest.env, &local(guest, &asset)).approve(
            &local(guest, &user),
            &local(guest, &bob),
            &880,
            &120,
        );
    }
    p.returns("deposit", (750i128, &user, &user, &bob), 750i128);
    assert_eq!(p.env().auths()[0].0, bob);
    p.rejects("deposit", (131i128, &user, &user, &bob));
    p.returns("balance", (&user,), 750i128);
    assert_eq!(
        token::TokenClient::new(p.env(), &asset).allowance(&user, &bob),
        130
    );
}

#[test]
fn withdrawals_and_redemptions_return_the_underlying_asset() {
    let (p, [asset, user, _]) = vault();
    p.returns("max_mint", (&user,), i128::MAX - 1);
    p.returns("max_deposit", (&user,), i128::MAX - 1);
    p.returns("deposit", (1_000i128, &user, &user, &user), 1_000i128);
    p.returns("max_redeem", (&user,), 1_000i128);
    p.returns("max_withdraw", (&user,), 1_000i128);
    p.returns("withdraw", (400i128, &user, &user, &user), 400i128);
    p.returns("redeem", (600i128, &user, &user, &user), 600i128);
    p.returns("total_supply", (), 0i128);
    assert_eq!(
        token::TokenClient::new(p.env(), &asset).balance(&user),
        100_000
    );
}

#[test]
fn an_expired_share_allowance_cannot_be_used_to_redeem() {
    let (p, [_, user, bob]) = vault();
    p.returns("deposit", (100i128, &user, &user, &user), 100i128);
    p.returns("approve", (&user, &bob, 50i128, 110u32), ());
    p.returns("redeem", (20i128, &bob, &user, &bob), 20i128);
    p.returns("transfer_from", (&bob, &user, &bob, 25i128), ());
    p.returns("allowance", (&user, &bob), 5i128);
    p.returns("balance", (&user,), 55i128);
    p.returns("transfer", (&bob, &user, 10i128), ());
    p.returns("balance", (&bob,), 15i128);
    advance(&p, 111, 1055);
    p.rejects("redeem", (1i128, &bob, &user, &bob));
    p.returns("total_supply", (), 80i128);
}

#[test]
fn a_donation_that_would_round_to_zero_never_takes_the_deposit() {
    let (p, [asset, user, _]) = vault();
    for guest in [&p.rust, &p.rattle] {
        token::TokenClient::new(&guest.env, &local(guest, &asset)).transfer(
            &local(guest, &user),
            &guest.address,
            &10_000,
        );
    }
    p.rejects("deposit", (1i128, &user, &user, &user));
    p.returns("total_assets", (), 10_000i128);
    p.returns("total_supply", (), 0i128);
    assert_eq!(
        token::TokenClient::new(p.env(), &asset).balance(&user),
        90_000
    );
}

// An independent two-account model checks both guests. With no donations,
// fees or decimals offset, every share represents exactly one asset.
#[test]
fn mixed_deposits_exits_and_transfers_preserve_shares_and_assets() {
    let (p, [asset, alice, bob]) = vault();
    let mut rng = super::super::sequences::Sequence(0x3fcd_a07e_9351_d8c2);
    let mut available = [100_000i128, 0];
    let mut shares = [0i128; 2];
    let users = [alice, bob];
    for _ in 0..128 {
        let from = (rng.word() & 1) as usize;
        let to = 1 - from;
        let amount = 1 + i128::from(rng.word() % 500);
        let sender = &users[from];
        let recipient = &users[to];
        match rng.word() % 3 {
            0 => {
                let args = (amount, recipient, sender, sender);
                if available[from] < amount {
                    p.rejects("deposit", args);
                } else {
                    p.returns("deposit", args, amount);
                    available[from] -= amount;
                    shares[to] += amount;
                }
            }
            1 => {
                let args = (amount, recipient, sender, sender);
                if shares[from] < amount {
                    p.rejects("withdraw", args);
                } else {
                    p.returns("withdraw", args, amount);
                    available[to] += amount;
                    shares[from] -= amount;
                }
            }
            _ => {
                let args = (sender, recipient, amount);
                if shares[from] < amount {
                    p.rejects("transfer", args);
                } else {
                    p.returns("transfer", args, ());
                    shares[from] -= amount;
                    shares[to] += amount;
                }
            }
        }
        let supply = shares[0] + shares[1];
        assert_eq!(supply + available[0] + available[1], 100_000);
        p.returns("total_supply", (), supply);
        p.returns("total_assets", (), supply);
        p.returns("balance", (&users[0],), shares[0]);
        p.returns("balance", (&users[1],), shares[1]);
    }
    for g in [&p.rust, &p.rattle] {
        let coin = token::TokenClient::new(&g.env, &local(g, &asset));
        assert_eq!(coin.balance(&local(g, &users[0])), available[0]);
        assert_eq!(coin.balance(&local(g, &users[1])), available[1]);
    }
}

#[test]
fn a_zero_deposit_completes_without_an_external_price_read() {
    let (p, [_, alice, bob]) = vault();
    p.returns("convert_to_shares", (0i128,), 0i128);
    p.returns("preview_mint", (0i128,), 0i128);
    p.returns("deposit", (0i128, &bob, &alice, &alice), 0i128);
    p.returns("mint", (0i128, &bob, &alice, &alice), 0i128);
    p.returns("total_assets", (), 0i128);
    p.returns("total_supply", (), 0i128);
}

#[test]
fn delegated_zero_exits_need_no_existing_allowance() {
    let (p, [_, alice, bob]) = vault();
    p.returns("redeem", (0i128, &bob, &alice, &bob), 0i128);
    p.returns("withdraw", (0i128, &bob, &alice, &bob), 0i128);
    p.returns("allowance", (&alice, &bob), 0i128);
}

#[test]
fn sending_shares_to_the_same_holder_keeps_their_balance() {
    let (p, [_, alice, bob]) = vault();
    p.returns("deposit", (12i128, &alice, &alice, &alice), 12i128);
    p.returns("transfer", (&alice, &alice, 12i128), ());
    p.rejects("transfer_from", (&alice, &alice, &bob, 1i128));
    p.returns("approve", (&alice, &alice, 3i128, 101u32), ());
    p.returns("transfer_from", (&alice, &alice, &alice, 2i128), ());
    p.returns("allowance", (&alice, &alice), 1i128);
    p.returns("balance", (&alice,), 12i128);
    p.returns("balance", (&bob,), 0i128);
}

#[test]
fn vault_limits_do_not_depend_on_receiver_identity() {
    let (p, [_, user, _]) = vault();
    p.returns("max_mint", (&p.rust.address,), i128::MAX - 1);
    p.returns("max_deposit", (&p.rust.address,), i128::MAX - 1);
    p.rejects("mint", (i128::MAX, &user, &user, &user));
    p.rejects("deposit", (i128::MAX, &user, &user, &user));
    p.returns("total_supply", (), 0i128);
}

#[test]
fn a_full_donation_doubles_the_price_and_saturates_the_deposit_limit() {
    let (p, [asset, user, _]) = vault();
    p.returns("deposit", (100i128, &user, &user, &user), 100i128);
    for guest in [&p.rust, &p.rattle] {
        token::TokenClient::new(&guest.env, &local(guest, &asset)).transfer(
            &local(guest, &user),
            &guest.address,
            &101,
        );
    }
    p.returns("max_mint", (&user,), i128::MAX / 2);
    p.returns("max_deposit", (&user,), i128::MAX);
    p.rejects("deposit", (1i128, &user, &user, &user));
    p.returns("deposit", (2i128, &user, &user, &user), 1i128);
}
