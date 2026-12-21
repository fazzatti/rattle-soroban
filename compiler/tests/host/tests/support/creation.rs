//! Exercise constructor failures through the Soroban create operation.
//! Run these scenarios against independent Rust guests and again against
//! the original OpenZeppelin binaries. Neither guest wraps the other.
use super::bytes;
use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Ledger, Snapshot},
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
fn retry(e: &Env, guest: &[u8], args: Vec<Val>, corrected: Vec<Val>) -> (Snapshot, ScVal) {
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
    let mut after = e.to_snapshot();
    let mut approvals = 0;
    for auths in &mut after.auth.0[before.auth.0.len()..] {
        for (_, invocation) in auths {
            if let SorobanAuthorizedFunction::CreateContractV2HostFn(ref mut input) =
                invocation.function
            {
                assert!(*input == request || *input == control);
                if *input == control {
                    approvals += 1;
                }
                input.executable = ContractExecutable::Wasm(Hash([0; 32]));
            }
        }
    }
    assert_eq!(approvals, 1, "missing create authorization for the retry");
    (after, created)
}

#[track_caller]
fn compare_rejections(name: &str, arguments: impl Fn(&Env) -> (Vec<Val>, Vec<Val>)) {
    let [rust, rattle] = bytes(name);
    assert_ne!(rust, rattle);
    let (a, b) = (setup(), setup());
    let ((left, valid), (right, counterpart)) = (arguments(&a), arguments(&b));
    assert_ne!(left, valid, "a retry needs corrected inputs");
    assert_eq!(
        ScVal::from(&valid),
        ScVal::from(&counterpart),
        "control inputs"
    );
    assert_eq!(
        ScVal::from(&left),
        ScVal::from(&right),
        "constructor inputs"
    );
    assert_eq!(
        a.to_ledger_snapshot(),
        b.to_ledger_snapshot(),
        "initial state"
    );
    let (rejected, expected) = retry(&a, &rust, left, valid);
    let (candidate, created) = retry(&b, &rattle, right, counterpart);
    assert_eq!(created, expected);
    assert_eq!(rejected.auth, candidate.auth, "constructor authorization");
    assert_eq!(rejected.events, candidate.events, "constructor events");
}

#[test]
fn a_vault_cannot_be_created_with_eleven_decimal_places_of_offset() {
    compare_rejections("vault", |e| {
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
    compare_rejections("vault", |e| {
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
    compare_rejections("collectible", |e| {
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
    compare_rejections("collectible", |e| {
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
    compare_rejections("collectible", |e| {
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
    compare_rejections("rwa", |e| {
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
