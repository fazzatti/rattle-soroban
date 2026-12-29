//! Local custody over a real Stellar asset. Compare both token ledgers as
//! well as the contract's retained receipt after every call.
use super::*;
use soroban_sdk::{contracttype, testutils::IssuerFlags, Error};

#[contracttype]
#[derive(Clone)]
struct Hold {
    beneficiary: Address,
    amount: i128,
    deadline: u64,
    closed: bool,
}

fn setup() -> (Pair, [Address; 4]) {
    example("pickup", |g, wasm, _| {
        let e = &g.env;
        let sender = Address::generate(e);
        let other = Address::generate(e);
        let recipient = Address::generate(e);
        let sac = e.register_stellar_asset_contract_v2(Address::generate(e));
        sac.issuer().set_flag(IssuerFlags::RevocableFlag);
        let asset = sac.address();
        e.mock_all_auths();
        let issuer = token::StellarAssetClient::new(e, &asset);
        issuer.mint(&sender, &100);
        issuer.mint(&other, &100);
        g.register(&g.address.clone(), wasm, (&asset,));
        [sender, other, recipient, asset]
    })
}

fn receipt(p: &Pair, sender: &Address, id: u64, recipient: &Address, amount: i128, closed: bool) {
    p.returns(
        "receipt",
        (sender, id),
        Hold {
            beneficiary: recipient.clone(),
            amount,
            deadline: 1010,
            closed,
        },
    );
}

// An extra invocation, including a read-only balance query, changes
// the SDK test host's recorded authorization history. Read both ledgers.
fn balance(p: &Pair, asset: &Address, owner: &Address, expected: i128) {
    for guest in [&p.rust, &p.rattle] {
        let coin = token::TokenClient::new(&guest.env, &local(guest, asset));
        assert_eq!(coin.balance(&local(guest, owner)), expected);
    }
}

#[test]
fn two_holds_settle_on_opposite_sides_of_the_deadline_exactly_once() {
    let (p, [sender, _, recipient, asset]) = setup();
    for (id, amount) in [(1u64, 30i128), (2, 20)] {
        p.returns("fund", (&sender, id, &recipient, amount, 1010u64), ());
        let auth = p.env().auths();
        assert_eq!(auth.len(), 1);
        assert_eq!(auth[0].0, sender);
        assert_eq!(auth[0].1.sub_invocations.len(), 1);
        receipt(&p, &sender, id, &recipient, amount, false);
    }
    balance(&p, &asset, &p.rust.address, 50);
    advance(&p, 101, 1009);
    assert_eq!(
        p.compare("release", (&sender, 1u64, true)),
        Err(Error::from_contract_error(5))
    );
    p.returns("release", (&sender, 1u64, false), ());
    assert_eq!(p.env().auths()[0].0, recipient);
    receipt(&p, &sender, 1, &recipient, 30, true);
    receipt(&p, &sender, 2, &recipient, 20, false);
    advance(&p, 102, 1010);
    assert_eq!(
        p.compare("release", (&sender, 2u64, false)),
        Err(Error::from_contract_error(5))
    );
    p.returns("release", (&sender, 2u64, true), ());
    assert_eq!(p.env().auths()[0].0, sender);
    for id in [1u64, 2] {
        for refund in [false, true] {
            assert_eq!(
                p.compare("release", (&sender, id, refund)),
                Err(Error::from_contract_error(4))
            );
        }
        assert_eq!(
            p.compare("fund", (&sender, id, &recipient, 1i128, 1020u64)),
            Err(Error::from_contract_error(2))
        );
    }
    balance(&p, &asset, &p.rust.address, 0);
    balance(&p, &asset, &sender, 70);
    balance(&p, &asset, &recipient, 30);
}

#[test]
fn invalid_terms_missing_keys_and_failed_funding_leave_no_receipt() {
    let (p, [sender, other, recipient, asset]) = setup();
    for (who, amount, deadline) in [
        (&sender, 1i128, 1010u64),
        (&recipient, 1, 1000),
        (&recipient, 0, 1010),
        (&recipient, i128::MIN, 1010),
        (&p.rust.address, 1, 1010),
    ] {
        assert_eq!(
            p.compare("fund", (&sender, 7u64, who, amount, deadline)),
            Err(Error::from_contract_error(1))
        );
    }
    p.rejects("fund", (&sender, 7u64, &recipient, 101i128, 1010u64));
    assert_eq!(
        p.compare("receipt", (&sender, 7u64)),
        Err(Error::from_contract_error(3))
    );
    assert_eq!(
        p.compare("release", (&sender, 7u64, false)),
        Err(Error::from_contract_error(3))
    );
    // Identical numeric ids with different owners must name different entries.
    p.returns("fund", (&sender, 7u64, &recipient, 8i128, 1010u64), ());
    p.returns("fund", (&other, 7u64, &recipient, 9i128, 1010u64), ());
    p.returns("release", (&other, 7u64, false), ());
    receipt(&p, &sender, 7, &recipient, 8, false);
    receipt(&p, &other, 7, &recipient, 9, true);
    balance(&p, &asset, &p.rust.address, 8);
}

#[test]
fn no_signature_or_a_failed_token_payout_leaves_the_receipt_open_for_retry() {
    let (p, [sender, _, recipient, asset]) = setup();
    unsigned(&p);
    p.rejects("fund", (&sender, 8u64, &recipient, 4i128, 1010u64));
    record_auth(&p);
    p.returns("fund", (&sender, 8u64, &recipient, 4i128, 1010u64), ());
    unsigned(&p);
    p.rejects("release", (&sender, 8u64, false));
    record_auth(&p);
    let authorize = |enabled: bool| {
        for guest in [&p.rust, &p.rattle] {
            let client = token::StellarAssetClient::new(&guest.env, &local(guest, &asset));
            client.set_authorized(&local(guest, &recipient), &enabled);
        }
    };
    authorize(false);
    p.rejects("release", (&sender, 8u64, false));
    receipt(&p, &sender, 8, &recipient, 4, false);
    balance(&p, &asset, &p.rust.address, 4);
    authorize(true);
    p.returns("release", (&sender, 8u64, false), ());
    receipt(&p, &sender, 8, &recipient, 4, true);
    balance(&p, &asset, &recipient, 4);
    balance(&p, &asset, &p.rust.address, 0);
}
