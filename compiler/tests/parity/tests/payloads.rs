//! Compare the encoded argument list with an independently written tuple.
//! These assertions would still catch a shared error in the two contracts.
use super::{access::allow, Pair};
use soroban_sdk::{
    testutils::{Address as _, MuxedAddress as _},
    Address, Env, IntoVal, MuxedAddress, Val, Vec,
};

fn parties(e: &Env) -> [Address; 3] {
    [
        Address::generate(e),
        Address::generate(e),
        Address::generate(e),
    ]
}

fn setup() -> (Pair, [Address; 3]) {
    let p = Pair::new("payloads");
    let addresses = parties(p.env());
    assert_eq!(addresses, parties(&p.rattle.env));
    (p, addresses)
}

#[test]
fn allowance_queries_put_the_owner_before_the_spender() {
    let (p, [u, s, _]) = setup();
    p.returns("token_allowance", (&u, &s), (&u, &s));
    p.returns("asset_allowance", (&u, &s), (&u, &s));
}

#[test]
fn approvals_keep_the_expiration_in_the_last_position() {
    let (p, [u, s, _]) = setup();
    let args = (&u, &s, i128::MAX, u32::MAX);
    p.returns("token_approve", args, args);
    p.returns("asset_approve", args, args);
}

#[test]
fn balance_queries_encode_a_singleton_vector() {
    let (p, [u, ..]) = setup();
    p.returns("token_balance", (&u,), (&u,));
    p.returns("asset_balance", (&u,), (&u,));
}

#[test]
fn a_token_payload_preserves_the_muxed_destination_and_signed_amount() {
    let (p, [u, v, _]) = setup();
    let to = MuxedAddress::new(v, u64::MAX);
    p.returns("token_transfer", (&u, &to, i128::MIN), (&u, &to, i128::MIN));
}

#[test]
fn a_stellar_asset_payload_does_not_strip_a_zero_muxed_id() {
    let (p, [u, v, _]) = setup();
    let to = MuxedAddress::new(v, 0);
    p.returns("asset_transfer", (&u, &to, 13i128), (&u, &to, 13i128));
}

#[test]
fn delegated_transfers_start_with_the_spender() {
    let (p, [u, v, s]) = setup();
    p.returns(
        "token_transfer_from",
        (&s, &u, &v, 1i128),
        (&s, &u, &v, 1i128),
    );
    p.returns(
        "asset_transfer_from",
        (&s, &u, &v, 2i128),
        (&s, &u, &v, 2i128),
    );
}

#[test]
fn a_burn_request_preserves_the_amount_without_enforcing_token_policy() {
    let (p, [u, ..]) = setup();
    p.returns("token_burn", (&u, -1i128), (&u, -1i128));
    p.returns("asset_burn", (&u, i128::MIN), (&u, i128::MIN));
}

#[test]
fn a_delegated_burn_preserves_both_principals() {
    let (p, [u, s, _]) = setup();
    p.returns("token_burn_from", (&s, &u, 0i128), (&s, &u, 0i128));
    p.returns("asset_burn_from", (&s, &u, -3i128), (&s, &u, -3i128));
}

#[test]
fn decimal_queries_encode_an_empty_vector_instead_of_a_unit_value() {
    let p = Pair::new("payloads");
    p.returns("token_decimals", (), Vec::<Val>::new(p.env()));
    p.returns("asset_decimals", (), Vec::<Val>::new(p.env()));
}

#[test]
fn name_queries_encode_an_empty_vector() {
    let p = Pair::new("payloads");
    p.returns("token_name", (), Vec::<Val>::new(p.env()));
    p.returns("asset_name", (), Vec::<Val>::new(p.env()));
}

#[test]
fn symbol_queries_encode_an_empty_vector() {
    let p = Pair::new("payloads");
    p.returns("token_symbol", (), Vec::<Val>::new(p.env()));
    p.returns("asset_symbol", (), Vec::<Val>::new(p.env()));
}

#[test]
fn a_change_of_admin_takes_only_the_next_address() {
    let (p, [u, ..]) = setup();
    p.returns("asset_set_admin", (&u,), (&u,));
}

#[test]
fn reading_the_admin_takes_no_arguments() {
    let p = Pair::new("payloads");
    p.returns("asset_admin", (), Vec::<Val>::new(p.env()));
}

#[test]
fn disabling_a_trustline_keeps_the_false_value() {
    let (p, [u, ..]) = setup();
    p.returns("asset_set_authorized", (&u, false), (&u, false));
}

#[test]
fn the_authorization_query_keeps_its_subject() {
    let (p, [u, ..]) = setup();
    p.returns("asset_authorized", (&u,), (&u,));
}

#[test]
fn mint_arguments_keep_the_recipient_first() {
    let (p, [u, ..]) = setup();
    p.returns("asset_mint", (&u, i128::MAX), (&u, i128::MAX));
}

#[test]
fn clawback_arguments_do_not_include_the_admin() {
    let (p, [u, ..]) = setup();
    p.returns("asset_clawback", (&u, 33i128), (&u, 33i128));
}

#[test]
fn the_trust_payload_names_the_account() {
    let (p, [u, ..]) = setup();
    p.returns("asset_trust", (&u,), (&u,));
}

#[test]
fn a_signature_for_the_exact_argument_vector_is_accepted() {
    let p = Pair::new("payloads");
    let [u, v, s] = parties(p.env());
    let args = (&s, &u, &v, 31i128);
    allow(&p.rust, &s, "sign", args.into_val(p.env()));
    let [a, b, c] = parties(&p.rattle.env);
    allow(
        &p.rattle,
        &c,
        "sign",
        (&c, &a, &b, 31i128).into_val(&p.rattle.env),
    );
    p.returns("sign", args, ());
}

#[test]
fn a_signature_with_the_owner_and_spender_swapped_is_insufficient() {
    let p = Pair::new("payloads");
    let [u, v, s] = parties(p.env());
    let swapped = (&u, &s, &v, 31i128);
    allow(&p.rust, &s, "sign", swapped.into_val(p.env()));
    let [a, b, c] = parties(&p.rattle.env);
    allow(
        &p.rattle,
        &c,
        "sign",
        (&a, &c, &b, 31i128).into_val(&p.rattle.env),
    );
    p.rejects("sign", (&s, &u, &v, 31i128));
}
