use super::support::*;
use soroban_sdk::{
    contractclient,
    testutils::{Address as _, MuxedAddress as _},
    token,
    xdr::ToXdr,
    Address, Bytes, BytesN, Env, Map, MuxedAddress, String, Symbol,
};
use std::sync::LazyLock;

#[contractclient(name = "SettlementClient")]
pub trait Settlement {
    fn settle(
        e: Env,
        from: Address,
        to: MuxedAddress,
        asset: Address,
        amount: i128,
        reference: String,
    ) -> BytesN<32>;
    fn quote(e: Env, request: i128, cap: i128) -> Map<Symbol, i128>;
    fn identify(e: Env, account: Address) -> MuxedAddress;
    fn as_key(e: Env, ref_bytes: Bytes) -> BytesN<32>;
    fn as_bytes(e: Env, reference: String) -> Bytes;
    fn commission(e: Env) -> i128;
    fn remainder(e: Env) -> i64;
}

fn deploy(e: &Env) -> Address {
    static WASM: LazyLock<Vec<u8>> =
        LazyLock::new(|| checked(include_str!("../../../fixtures/settlement.rt")));
    e.register(WASM.as_slice(), ())
}

#[test]
fn a_signed_muxed_payment_binds_its_receipt_to_the_exact_xdr_and_rejects_replay() {
    let e = environment();
    e.mock_all_auths();
    let id = deploy(&e);
    let c = SettlementClient::new(&e, &id);
    let payer = Address::generate(&e);
    let recipient = Address::generate(&e);
    let to = MuxedAddress::new(&recipient, 77);
    let token = asset(&e, &payer);
    let memo = String::from_str(&e, "Ticket #845");
    let expected = e
        .crypto()
        .sha256(
            &(
                payer.clone(),
                to.clone(),
                token.clone(),
                250i128,
                memo.clone(),
            )
                .to_xdr(&e),
        )
        .to_bytes();
    assert_eq!(c.settle(&payer, &to, &token, &250, &memo), expected);
    assert!(c.try_settle(&payer, &to, &token, &250, &memo).is_err());
    assert_eq!(token::Client::new(&e, &token).balance(&recipient), 250);
}

#[test]
fn a_failed_payment_does_not_leave_a_receipt() {
    let e = environment();
    e.mock_all_auths();
    let id = deploy(&e);
    let c = SettlementClient::new(&e, &id);
    let payer = Address::generate(&e);
    let to = MuxedAddress::from(Address::generate(&e));
    let token = asset(&e, &payer);
    let memo = String::from_str(&e, "retry");
    assert!(c.try_settle(&payer, &to, &token, &100_001, &memo).is_err());
    token::StellarAssetClient::new(&e, &token).mint(&payer, &1);
    c.settle(&payer, &to, &token, &100_001, &memo);
    assert_eq!(token::Client::new(&e, &token).balance(&payer), 0);
}

#[test]
fn the_quote_clamps_inline_and_object_values_to_the_configured_limits() {
    let e = environment();
    let id = deploy(&e);
    let c = SettlementClient::new(&e, &id);
    let key = Symbol::new(&e, "available");
    assert_eq!(c.quote(&i128::MIN, &5).get(key.clone()), Some(0));
    assert_eq!(
        c.quote(&i128::MAX, &(i128::MAX - 1)).get(key.clone()),
        Some(i128::MAX - 1)
    );
    assert_eq!(c.quote(&12, &99).get(key), Some(12));
}

#[test]
fn ordinary_accounts_do_not_gain_routing_ids() {
    let e = environment();
    let id = deploy(&e);
    let c = SettlementClient::new(&e, &id);
    let who = Address::generate(&e);
    let to = c.identify(&who);
    assert_eq!(to.address(), who);
    assert_eq!(to.id(), None);
}

#[test]
fn receipt_bytes_reject_incorrect_lengths_and_preserve_utf8() {
    let e = environment();
    let id = deploy(&e);
    let c = SettlementClient::new(&e, &id);
    let s = "Référence n°5";
    assert_eq!(
        c.as_bytes(&String::from_str(&e, s)),
        Bytes::from_slice(&e, s.as_bytes())
    );
    assert_eq!(
        c.as_key(&Bytes::from_slice(&e, &[0xfe; 32])).to_array(),
        [0xfe; 32]
    );
    assert!(c.try_as_key(&Bytes::from_slice(&e, &[0xfe; 31])).is_err());
}

#[test]
fn signed_division_and_remainder_follow_truncation_toward_zero() {
    let e = environment();
    let id = deploy(&e);
    let c = SettlementClient::new(&e, &id);
    assert_eq!(c.commission(), -2);
    assert_eq!(c.remainder(), -1);
}
