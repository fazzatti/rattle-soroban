//! Exercise __check_auth through the SDK callback with real test signatures.
//! Only the separate state-transition tests use authorization recording.
use super::support::*;
use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    auth::{Context, ContractContext},
    contractclient, contracttype,
    testutils::{Address as _, Ledger},
    token, vec, Address, BytesN, Env, Error, IntoVal, Symbol, Vec,
};
use std::sync::LazyLock;

#[contracttype]
#[derive(Clone)]
pub struct Witness {
    pub key: BytesN<32>,
    pub signature: BytesN<64>,
}

#[contractclient(name = "WalletClient")]
pub trait Wallet {
    fn send(e: Env, recipient: Address, amount: i128);
    fn allow(e: Env, recipient: Address, enabled: bool);
    fn schedule_recovery(e: Env, replacement: BytesN<32>);
    fn cancel_recovery(e: Env);
    fn finish_recovery(e: Env);
}

struct Account {
    e: Env,
    wallet: Address,
    asset: Address,
    first: SigningKey,
    second: SigningKey,
    backup: SigningKey,
}

fn public(e: &Env, key: &SigningKey) -> BytesN<32> {
    BytesN::from_array(e, key.verifying_key().as_bytes())
}

fn witness(e: &Env, key: &SigningKey, payload: &BytesN<32>) -> Witness {
    Witness {
        key: public(e, key),
        signature: BytesN::from_array(e, &key.sign(&payload.to_array()).to_bytes()),
    }
}

fn account() -> Account {
    static WASM: LazyLock<std::vec::Vec<u8>> =
        LazyLock::new(|| checked(include_str!("../../../fixtures/wallet.rt")));
    let e = environment();
    let asset = e
        .register_stellar_asset_contract_v2(Address::generate(&e))
        .address();
    let first = SigningKey::from_bytes(&[1; 32]);
    let second = SigningKey::from_bytes(&[2; 32]);
    let backup = SigningKey::from_bytes(&[3; 32]);
    let args = (
        &asset,
        public(&e, &first),
        public(&e, &second),
        public(&e, &backup),
        Address::generate(&e),
        Address::generate(&e),
        80i128,
    );
    let wallet = e.register(WASM.as_slice(), args);
    Account {
        e,
        wallet,
        asset,
        first,
        second,
        backup,
    }
}

fn context(e: &Env, contract: &Address, method: &str) -> Vec<Context> {
    vec![
        e,
        Context::Contract(ContractContext {
            contract: contract.clone(),
            fn_name: Symbol::new(e, method),
            args: vec![e],
        }),
    ]
}

#[test]
fn a_primary_and_backup_reach_the_threshold_for_the_wallet() {
    let Account {
        e,
        wallet,
        first,
        backup,
        ..
    } = account();
    let payload = BytesN::from_array(&e, &[51; 32]);
    let sigs = vec![
        &e,
        witness(&e, &first, &payload),
        witness(&e, &backup, &payload),
    ];
    let result = e.try_invoke_contract_check_auth::<Error>(
        &wallet,
        &payload,
        sigs.into_val(&e),
        &context(&e, &wallet, "send"),
    );
    assert_eq!(result, Ok(()));
}

#[test]
fn an_identical_signer_cannot_count_twice() {
    let Account {
        e, wallet, first, ..
    } = account();
    let payload = BytesN::from_array(&e, &[52; 32]);
    let first = witness(&e, &first, &payload);
    let sigs = vec![&e, first.clone(), first];
    let result = e.try_invoke_contract_check_auth::<Error>(
        &wallet,
        &payload,
        sigs.into_val(&e),
        &context(&e, &wallet, "send"),
    );
    assert_eq!(result, Err(Ok(Error::from_contract_error(4))));
}

#[test]
fn a_single_primary_has_insufficient_weight() {
    let Account {
        e, wallet, first, ..
    } = account();
    let payload = BytesN::from_array(&e, &[12; 32]);
    let sigs = vec![&e, witness(&e, &first, &payload)];
    let result = e.try_invoke_contract_check_auth::<Error>(
        &wallet,
        &payload,
        sigs.into_val(&e),
        &context(&e, &wallet, "send"),
    );
    assert_eq!(result, Err(Ok(Error::from_contract_error(5))));
}

#[test]
fn a_signature_on_a_different_payload_is_rejected() {
    let Account {
        e,
        wallet,
        first,
        second,
        ..
    } = account();
    let payload = BytesN::from_array(&e, &[14; 32]);
    let other = BytesN::from_array(&e, &[15; 32]);
    let sigs = vec![
        &e,
        witness(&e, &first, &payload),
        witness(&e, &second, &other),
    ];
    let result = e.try_invoke_contract_check_auth::<Error>(
        &wallet,
        &payload,
        sigs.into_val(&e),
        &context(&e, &wallet, "allow"),
    );
    assert!(result.is_err());
}

#[test]
fn a_valid_pair_cannot_use_the_wallet_as_an_unrestricted_signer() {
    let Account {
        e,
        wallet,
        first,
        second,
        asset,
        ..
    } = account();
    let payload = BytesN::from_array(&e, &[16; 32]);
    let sigs = vec![
        &e,
        witness(&e, &first, &payload),
        witness(&e, &second, &payload),
    ];
    let result = e.try_invoke_contract_check_auth::<Error>(
        &wallet,
        &payload,
        sigs.into_val(&e),
        &context(&e, &asset, "transfer"),
    );
    assert_eq!(result, Err(Ok(Error::from_contract_error(3))));
}

#[test]
fn the_daily_limit_changes_only_at_the_next_utc_day() {
    let Account {
        e, wallet, asset, ..
    } = account();
    let recipient = Address::generate(&e);
    e.mock_all_auths();
    token::StellarAssetClient::new(&e, &asset).mint(&wallet, &1000);
    let client = WalletClient::new(&e, &wallet);
    assert!(client.try_send(&recipient, &1).is_err());
    client.allow(&recipient, &true);
    client.send(&recipient, &80);
    assert!(client.try_send(&recipient, &1).is_err());
    e.ledger().set_timestamp(86400);
    client.send(&recipient, &1);
    assert_eq!(token::Client::new(&e, &asset).balance(&recipient), 81);
}

#[test]
fn two_guardians_must_wait_before_replacing_an_owner() {
    let Account {
        e,
        wallet,
        first,
        backup,
        ..
    } = account();
    let client = WalletClient::new(&e, &wallet);
    e.mock_all_auths();
    let replacement = SigningKey::from_bytes(&[5; 32]);
    client.schedule_recovery(&public(&e, &replacement));
    assert_eq!(e.auths().len(), 2);
    assert!(client.try_finish_recovery().is_err());
    e.ledger().set_sequence_number(17380);
    client.finish_recovery();
    let payload = BytesN::from_array(&e, &[23; 32]);
    let sigs = vec![
        &e,
        witness(&e, &first, &payload),
        witness(&e, &backup, &payload),
    ];
    assert!(e
        .try_invoke_contract_check_auth::<Error>(
            &wallet,
            &payload,
            sigs.into_val(&e),
            &context(&e, &wallet, "allow")
        )
        .is_err());
    let next = vec![
        &e,
        witness(&e, &replacement, &payload),
        witness(&e, &backup, &payload),
    ];
    assert_eq!(
        e.try_invoke_contract_check_auth::<Error>(
            &wallet,
            &payload,
            next.into_val(&e),
            &context(&e, &wallet, "allow")
        ),
        Ok(())
    );
}
