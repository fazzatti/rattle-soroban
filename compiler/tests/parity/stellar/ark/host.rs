//! Reproduce the upstream library import with its real Wasm cost.
//! Only the second, isolated simulation receives a higher CPU allowance.
//! The ordinary guest suites always run under their original budgets.
use ark_bn254::{G1Affine, G2Affine};
use ark_ec::AffineRepr;
use ark_serialize::CanonicalSerialize;
use soroban_env_host::{
    budget::Budget,
    e2e_invoke::{invoke_host_function_in_recording_mode, RecordingInvocationAuthMode},
};
use soroban_sdk::{
    contracttype, symbol_short,
    testutils::EnvTestConfig,
    xdr::{
        AccountId, HostFunction, InvokeContractArgs, PublicKey, ScAddress, ScErrorCode,
        ScErrorType, ScVal, Uint256,
    },
    Bytes, BytesN, Env, Error, IntoVal, TryFromVal, Val,
};
use std::{fmt::Write, fs, path::PathBuf, rc::Rc};

#[contracttype]
struct MockProof {
    g1: BytesN<64>,
    g2: BytesN<128>,
}

fn encode<const N: usize>(env: &Env, value: impl CanonicalSerialize) -> BytesN<N> {
    let mut buf = [0u8; N];
    let mut writer = &mut buf[..];
    value.serialize_uncompressed(&mut writer).unwrap();
    assert!(writer.is_empty());
    BytesN::from_array(env, &buf)
}

// Both the simulation API and an invocation itself can return HostError.
// Preserve the exact category and code. A decoding failure, regular trap
// or other unrelated error must never be reported as a budget rejection.
fn run(wasm: &[u8], log: &mut String) {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let address = env.register(wasm, ());
    let snapshot = Rc::new(env.to_ledger_snapshot());
    let example = |first: G1Affine| {
        let input = MockProof {
            g1: encode(&env, first),
            g2: encode(&env, G2Affine::generator()),
        };
        let word: Val = input.into_val(&env);
        ScVal::try_from_val(&env, &word).unwrap()
    };
    // Neither malformed input is a proof. The decoder must reject an
    // incorrect top-level tag or a map with empty fixed-width fields
    // before entering the imported library under either CPU allowance.
    let empty_fields: Val = soroban_sdk::map![
        &env,
        (symbol_short!("g1"), Bytes::new(&env)),
        (symbol_short!("g2"), Bytes::new(&env)),
    ]
    .into_val(&env);
    for (case, argument, expected) in [
        ("generators", example(G1Affine::generator()), Some(false)),
        ("identity", example(G1Affine::zero()), Some(true)),
        ("wrong_tag", ScVal::Bool(false), None),
        (
            "empty_fields",
            ScVal::try_from_val(&env, &empty_fields).unwrap(),
            None,
        ),
    ] {
        let operation = HostFunction::InvokeContract(InvokeContractArgs {
            contract_address: ScAddress::from(&address),
            function_name: "mock_verify".try_into().unwrap(),
            args: vec![argument].try_into().unwrap(),
        });
        for diagnostic in [false, true] {
            let budget = Budget::default();
            let standard = budget.get_cpu_insns_remaining().unwrap();
            if diagnostic {
                budget.reset_cpu_limit(1_000_000_000).unwrap();
            }
            let limit = budget.get_cpu_insns_remaining().unwrap();
            let outcome = invoke_host_function_in_recording_mode(
                &budget,
                false,
                &operation,
                &AccountId(PublicKey::PublicKeyTypeEd25519(Uint256([77; 32]))),
                RecordingInvocationAuthMode::recording(false, false),
                snapshot.ledger_info(),
                snapshot.clone(),
                [41; 32],
                &mut Vec::new(),
            )
            .and_then(|call| {
                assert!(call.auth.is_empty());
                assert!(call.contract_events.is_empty());
                assert!(call.resources.footprint.read_write.is_empty());
                call.invoke_result
            })
            .map_err(|e| e.error);
            let cpu = budget.get_cpu_insns_consumed().unwrap();
            let memory = budget.get_mem_bytes_consumed().unwrap();
            assert!(!budget.mem_limit_exceeded().unwrap());
            let status = match (expected, diagnostic) {
                (None, _) => {
                    assert_eq!(
                        outcome,
                        Err(Error::from_type_and_code(
                            ScErrorType::WasmVm,
                            ScErrorCode::InvalidAction
                        )),
                        "{case}"
                    );
                    assert!(!budget.cpu_limit_exceeded().unwrap());
                    assert!(cpu < standard);
                    "invalid_argument"
                }
                (Some(_), false) => {
                    assert_eq!(
                        outcome,
                        Err(Error::from_type_and_code(
                            ScErrorType::Budget,
                            ScErrorCode::ExceededLimit
                        ))
                    );
                    assert!(budget.cpu_limit_exceeded().unwrap());
                    "cpu_exceeded"
                }
                (Some(expected), true) => {
                    assert_eq!(outcome, Ok(ScVal::Bool(expected)));
                    assert!(cpu > standard);
                    assert!(cpu <= limit);
                    if expected {
                        "true"
                    } else {
                        "false"
                    }
                }
            };
            writeln!(log, "{case},{limit},{cpu},{memory},{status}").unwrap();
        }
    }
}

#[test]
fn imported_library_runs_are_identical_including_the_default_cpu_rejection() {
    let dir = PathBuf::from(std::env::var_os("RATTLE_ARK_ARTIFACTS").expect("run make test-ark"));
    let reference = fs::read(dir.join("soroban_ark_bn254_contract.wasm")).unwrap();
    let sdk = fs::read(dir.join("sdk.wasm")).unwrap();
    assert_eq!(reference, sdk);
    let mut original = String::new();
    let mut actual = String::new();
    run(&reference, &mut original);
    run(&sdk, &mut actual);
    assert_eq!(original, actual);
    let csv = format!("input,cpu_limit,cpu_used,memory_bytes,result\n{actual}");
    print!("{csv}");
    fs::write(dir.join("budget.csv"), csv).unwrap();
}
