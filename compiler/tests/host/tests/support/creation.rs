//! Exercise constructor failures through the Soroban create operation.
//! Reject invalid inputs without changing the ledger. A corrected retry
//! at the same preimage must create the contract with one authorization.
use super::{COLLECTIBLE, RWA, VAULT};
use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Ledger},
    xdr::{
        ContractExecutable, ContractIdPreimage, ContractIdPreimageFromAddress,
        CreateContractArgsV2, Hash, HostFunction, ScErrorCode, ScErrorType, ScVal,
        SorobanAuthorizedFunction, Uint256,
    },
    Address, Env, Error, IntoVal, String as Text, Val, Vec,
};

fn setup() -> Env {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    env.ledger().set_sequence_number(100);
    env.mock_all_auths();
    env
}

// A direct host call exposes the returned error without converting a
// rejected constructor into a Rust panic. Keep the upload outside the
// snapshot so failure has to preserve the already uploaded code, too.
fn retry(e: &Env, guest: &[u8], args: Vec<Val>, corrected: Vec<Val>) {
    let hash = Hash(e.deployer().upload_contract_wasm(guest).into());
    let before = e.to_snapshot();
    let arguments: std::vec::Vec<ScVal> = args.iter().map(|v| v.into_val(e)).collect();
    let request = CreateContractArgsV2 {
        contract_id_preimage: ContractIdPreimage::Address(ContractIdPreimageFromAddress {
            address: (&Address::generate(e)).into(),
            salt: Uint256([19; 32]),
        }),
        executable: ContractExecutable::Wasm(hash.clone()),
        constructor_args: arguments.try_into().unwrap(),
    };
    let err = e
        .host()
        .invoke_function(HostFunction::CreateContractV2(request.clone()))
        .unwrap_err();
    // The host deliberately maps all recoverable constructor failures to
    // InvalidAction. Do not claim a specific contract error for this case.
    assert_eq!(
        err.error,
        Error::from_type_and_code(ScErrorType::Context, ScErrorCode::InvalidAction)
    );
    assert_eq!(
        e.to_ledger_snapshot(),
        before.ledger,
        "failed creation changed the ledger"
    );
    // Retry at exactly the same preimage. This rules out unrelated causes
    // such as a bad executable, a wrong network or missing deploy authority.
    let corrected_args: std::vec::Vec<ScVal> = corrected.iter().map(|v| v.into_val(e)).collect();
    let control = CreateContractArgsV2 {
        constructor_args: corrected_args.try_into().unwrap(),
        ..request.clone()
    };
    let created = e
        .host()
        .invoke_function(HostFunction::CreateContractV2(control.clone()))
        .unwrap();
    assert!(matches!(created, ScVal::Address(_)));
    let after = e.to_snapshot();
    let mut approvals = 0;
    for auths in &after.auth.0[before.auth.0.len()..] {
        for (_, invocation) in auths {
            if let SorobanAuthorizedFunction::CreateContractV2HostFn(ref input) =
                invocation.function
            {
                assert!(*input == request || *input == control);
                if *input == control {
                    approvals += 1;
                }
            }
        }
    }
    assert_eq!(approvals, 1, "missing create authorization for the retry");
}

#[track_caller]
fn check_rejection(guest: &[u8], arguments: impl FnOnce(&Env) -> (Vec<Val>, Vec<Val>)) {
    let env = setup();
    let (invalid, valid) = arguments(&env);
    assert_ne!(invalid, valid, "a retry needs corrected inputs");
    retry(&env, guest, invalid, valid);
}

#[test]
fn a_vault_cannot_be_created_with_eleven_decimal_places_of_offset() {
    check_rejection(&VAULT, |e| {
        let asset = e
            .register_stellar_asset_contract_v2(Address::generate(e))
            .address();
        let args: Vec<Val> = (
            Text::from_str(e, "Shares"),
            Text::from_str(e, "SH"),
            asset,
            11u32,
        )
            .into_val(e);
        let mut valid = args.clone();
        valid.set(3, 10u32.into_val(e));
        (args, valid)
    });
}

#[test]
fn a_vault_cannot_be_created_with_a_missing_underlying_contract() {
    check_rejection(&VAULT, |e| {
        let asset = e
            .register_stellar_asset_contract_v2(Address::generate(e))
            .address();
        let args: Vec<Val> = (
            Text::from_str(e, "Shares"),
            Text::from_str(e, "SH"),
            Address::generate(e),
            0u32,
        )
            .into_val(e);
        let mut valid = args.clone();
        valid.set(2, asset.into_val(e));
        (args, valid)
    });
}

#[test]
fn a_collection_rejects_a_uri_over_two_hundred_bytes() {
    check_rejection(&COLLECTIBLE, |e| {
        let args: Vec<Val> = (
            Text::from_str(e, &"a".repeat(201)),
            Text::from_str(e, "Collection"),
            Text::from_str(e, "ART"),
            Address::generate(e),
        )
            .into_val(e);
        let mut valid = args.clone();
        valid.set(0, Text::from_str(e, &"a".repeat(200)).into_val(e));
        (args, valid)
    });
}

#[test]
fn a_collection_checks_the_name_in_utf8_bytes() {
    check_rejection(&COLLECTIBLE, |e| {
        let args: Vec<Val> = (
            Text::from_str(e, "art:"),
            Text::from_str(e, &"é".repeat(21)),
            Text::from_str(e, "ART"),
            Address::generate(e),
        )
            .into_val(e);
        let mut valid = args.clone();
        valid.set(1, Text::from_str(e, &"é".repeat(20)).into_val(e));
        (args, valid)
    });
}

#[test]
fn a_collection_rejects_an_eleven_byte_symbol() {
    check_rejection(&COLLECTIBLE, |e| {
        let args: Vec<Val> = (
            Text::from_str(e, "art:"),
            Text::from_str(e, "Collection"),
            Text::from_str(e, "ABCDEFGHIJK"),
            Address::generate(e),
        )
            .into_val(e);
        let mut valid = args.clone();
        valid.set(2, Text::from_str(e, "ABCDEFGHIJ").into_val(e));
        (args, valid)
    });
}

#[test]
fn an_issuer_cannot_be_created_without_its_identity_verifier() {
    check_rejection(&RWA, |e| {
        let args: Vec<Val> = (
            Text::from_str(e, "Units"),
            Text::from_str(e, "UNT"),
            Address::generate(e),
            Address::generate(e),
            Address::generate(e),
        )
            .into_val(e);
        let mut valid = args.clone();
        valid.push_back(Address::generate(e).into_val(e));
        (args, valid)
    });
}
