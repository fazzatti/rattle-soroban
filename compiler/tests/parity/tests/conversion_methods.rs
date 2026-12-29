//! Cross-check conversions and other trait impls against SDK 30.1. A
//! singleton Vec carries the decoded value (even Void or Error). The
//! empty Vec denotes a recoverable conversion failure, never a trap.
use super::{artifacts, compare_state, metrics, Pair};
use soroban_sdk::{
    auth::{
        Context, ContractContext, CreateContractHostFnContext,
        CreateContractWithConstructorHostFnContext, InvokerContractAuthEntry,
        SubContractInvocation,
    },
    crypto::{
        bls12_381::{Bls12381Fp, Bls12381Fp2, Bls12381Fr, Bls12381G1Affine, Bls12381G2Affine},
        bn254::{Bn254Fp, Bn254Fr, Bn254G1Affine, Bn254G2Affine},
    },
    testutils::MuxedAddress as _,
    xdr::{ScError, ScErrorCode, ScSpecEntry, ScVal},
    Bytes, BytesN, ContractExecutable, ContractExecutableRef, Duration, Env, Executable, IntoVal,
    MuxedAddress, String as SdkString, Symbol, Timepoint, TryFromVal, Val, I256, U256,
};
use std::{collections::BTreeSet, fs, io::Write};

fn wire(e: &Env, value: impl IntoVal<Env, Val>) -> ScVal {
    ScVal::try_from_val(e, &value.into_val(e)).unwrap()
}

// Build the authorization records with the SDK. Field names, nesting,
// discriminator spelling and key order come from the reference types.
fn records(pair: &Pair, ty: &str) -> Vec<ScVal> {
    let e = pair.env();
    let owner = &pair.rust.address;
    let context = || ContractContext {
        contract: owner.clone(),
        fn_name: Symbol::new(e, "deposit"),
        args: (7u32, true).into_val(e),
    };
    let reference = || ContractExecutableRef {
        owner: owner.clone(),
        tag: SdkString::from_str(e, "v1"),
    };
    let hash = || BytesN::from_array(e, &[0x35; 32]);
    let create = || CreateContractHostFnContext {
        executable: ContractExecutable::Wasm(hash()),
        salt: BytesN::from_array(e, &[0xa5; 32]),
    };
    let with_args = || CreateContractWithConstructorHostFnContext {
        executable: ContractExecutable::ExternalRef(reference()),
        salt: BytesN::from_array(e, &[0x97; 32]),
        constructor_args: (13u32,).into_val(e),
    };
    let nested = || SubContractInvocation {
        context: context(),
        sub_invocations: soroban_sdk::vec![
            e,
            InvokerContractAuthEntry::CreateContractHostFn(create())
        ],
    };
    match ty {
        "ContractContext" => vec![wire(e, context())],
        "ContractExecutableRef" => vec![wire(e, reference())],
        "CreateContractHostFnContext" => vec![wire(e, create())],
        "CreateContractWithConstructorHostFnContext" => vec![wire(e, with_args())],
        "SubContractInvocation" => vec![wire(e, nested())],
        "Context" => vec![
            wire(e, Context::Contract(context())),
            wire(e, Context::CreateContractHostFn(create())),
            wire(e, Context::CreateContractWithCtorHostFn(with_args())),
        ],
        "InvokerContractAuthEntry" => vec![
            wire(e, InvokerContractAuthEntry::Contract(nested())),
            wire(e, InvokerContractAuthEntry::CreateContractHostFn(create())),
            wire(
                e,
                InvokerContractAuthEntry::CreateContractWithCtorHostFn(with_args()),
            ),
        ],
        "ContractExecutable" => vec![
            wire(e, ContractExecutable::Wasm(hash())),
            wire(e, ContractExecutable::ExternalRef(reference())),
        ],
        "Executable" => vec![
            wire(e, Executable::Wasm(hash())),
            wire(e, Executable::StellarAsset),
            wire(e, Executable::Account),
        ],
        _ => panic!("unhandled SDK conversion sample {ty}"),
    }
}

// Exercise only the SDK wire encodings. Its documented uncompressed
// identity samples need no group operations or arbitrary point generation.
fn bls_identity<const N: usize>(e: &Env) -> BytesN<N> {
    let mut data = [0; N];
    data[0] = 0x40;
    BytesN::from_array(e, &data)
}

fn words(n: usize) -> ScVal {
    assert!(n <= 13);
    let items = (0..n)
        .map(|i| ScVal::U32(37 + i as u32))
        .collect::<Vec<_>>();
    ScVal::Vec(Some(items.try_into().unwrap()))
}

fn tuple_width(ty: &str) -> usize {
    let fields = ty.strip_prefix('(').unwrap().strip_suffix(')').unwrap();
    let mut n = 0;
    for field in fields.trim_end_matches(',').split(',') {
        assert_eq!(field.trim(), "u32", "unexpected tuple shape {ty}");
        n += 1;
    }
    n
}

fn valid(pair: &Pair, ty: &str) -> Vec<ScVal> {
    let e = pair.env();
    let address = &pair.rust.address;
    let error = || ScVal::Error(ScError::Contract(u32::MAX));
    let sample = match ty {
        "()" => ScVal::Void,
        "Val" => return vec![ScVal::Void, error(), words(2)],
        "bool" => return vec![ScVal::Bool(false), ScVal::Bool(true)],
        "i32" => ScVal::I32(i32::MIN),
        "u32" => ScVal::U32(u32::MAX),
        "i64" => return vec![ScVal::I64(-2), ScVal::I64(i64::MIN)],
        "u64" => return vec![ScVal::U64(3), ScVal::U64(u64::MAX)],
        "i128" => return vec![wire(e, -3i128), wire(e, i128::MIN)],
        "u128" => return vec![wire(e, 7u128), wire(e, u128::MAX)],
        "I256" => wire(e, I256::from_parts(e, -3, 2, 1, 0)),
        "U256" => wire(e, U256::from_parts(e, 2, 3, 5, 7)),
        "Timepoint" => wire(e, Timepoint::from_unix(e, u64::MAX)),
        "Duration" => wire(e, Duration::from_seconds(e, 86_400)),
        "Address" => wire(e, address),
        "MuxedAddress" => {
            return vec![
                wire(e, address),
                wire(e, MuxedAddress::new(address, u64::MAX)),
            ]
        }
        "Bytes" | "Hash<32>" | "BytesN<4>" | "[u8; 4]" | "[u8]" => {
            wire(e, Bytes::from_slice(e, b"Code"))
        }
        "String" | "str" => wire(e, SdkString::from_str(e, "Code")),
        "Symbol" => {
            return vec![
                wire(e, Symbol::new(e, "Code")),
                wire(e, Symbol::new(e, "settlement")),
            ]
        }
        "xdr::ScError" => return vec![ScVal::U32(0), ScVal::U32(7), ScVal::U32(u32::MAX)],
        "xdr::Error" => ScVal::Void,
        "Error" | "ConversionError" => {
            return vec![
                error(),
                ScVal::Error(ScError::Value(ScErrorCode::UnexpectedType)),
            ]
        }
        "Result<u32, Error>" => return vec![ScVal::U32(11), error()],
        "Option<u32>" => return vec![ScVal::U32(17), ScVal::Void],
        "Map<u32, i32>" => wire(e, soroban_sdk::map![e, (7u32, -4i32), (9u32, 2i32)]),
        "Vec<u32>" | "Vec<Val>" => words(3),
        "Bn254Fp" => wire(e, Bn254Fp::from_array(e, &[1; 32])),
        "Bn254Fr" => wire(e, Bn254Fr::from_u256(U256::from_u32(e, 7))),
        "Bn254G1Affine" => wire(
            e,
            Bn254G1Affine::from_bytes(BytesN::from_array(e, &[0; 64])),
        ),
        "Bn254G2Affine" => wire(
            e,
            Bn254G2Affine::from_bytes(BytesN::from_array(e, &[0; 128])),
        ),
        "Bls12381Fp" => wire(e, Bls12381Fp::from_array(e, &[1; 48])),
        "Bls12381Fp2" => wire(e, Bls12381Fp2::from_array(e, &[1; 96])),
        "Bls12381Fr" => wire(e, Bls12381Fr::from_u256(U256::from_u32(e, 5))),
        "Bls12381G1Affine" => wire(e, Bls12381G1Affine::from_bytes(bls_identity(e))),
        "Bls12381G2Affine" => wire(e, Bls12381G2Affine::from_bytes(bls_identity(e))),
        t if t.starts_with("[Val;") => {
            let n = t[5..].strip_suffix(']').unwrap().trim().parse().unwrap();
            words(n)
        }
        t if t.starts_with('(') => words(tuple_width(t)),
        _ => return records(pair, ty),
    };
    vec![sample]
}

fn cases(pair: &Pair, src: &str, dst: &str) -> Vec<(ScVal, bool)> {
    let src = src.trim_start_matches('&').trim_start_matches("mut ");
    let dst = dst.trim_start_matches('&').trim_start();
    let ty = if src == "Val" { dst } else { src };
    let mut samples = valid(pair, ty)
        .into_iter()
        .map(|v| (v, true))
        .collect::<Vec<_>>();
    // Only a Val source can take an arbitrary tag without failing in the
    // fixture's preliminary input decode. Val -> Val cannot fail.
    if src == "Val" && dst != "Val" {
        let wrong = if dst == "bool" {
            ScVal::U32(0)
        } else {
            ScVal::Bool(false)
        };
        samples.push((wrong, false));
        if matches!(dst, "BytesN<4>" | "[u8; 4]") {
            samples.push((
                wire(pair.env(), Bytes::from_slice(pair.env(), b"bad")),
                false,
            ));
        } else if dst.starts_with('(') && dst != "()" {
            let mut fields = vec![ScVal::U32(7); tuple_width(dst)];
            *fields.last_mut().unwrap() = ScVal::I32(7);
            samples.push((ScVal::Vec(Some(fields.try_into().unwrap())), false));
        }
    }
    if src == "Bytes" && matches!(dst, "BytesN<4>" | "[u8; 4]") {
        for bytes in [&b"bad"[..], b"extra", b""] {
            samples.push((
                wire(pair.env(), Bytes::from_slice(pair.env(), bytes)),
                false,
            ));
        }
    }
    samples
}

// Give ordered types equal values in distinct handles, then inputs in
// both orders. One tag alone would miss a tie or a reversed comparison.
fn operands(pair: &Pair, ty: &str) -> Vec<ScVal> {
    let e = pair.env();
    let mut values = valid(pair, ty);
    let other = match ty {
        "Address" => wire(
            e,
            soroban_sdk::Address::from_str(
                e,
                "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
            ),
        ),
        "Bytes" | "BytesN<4>" | "[u8; 4]" => wire(e, Bytes::from_slice(e, b"Zero")),
        "String" => wire(e, SdkString::from_str(e, "Zero")),
        "Vec<u32>" => words(2),
        "Map<u32, i32>" => wire(e, soroban_sdk::map![e, (7u32, 0i32)]),
        "I256" => wire(e, I256::from_i32(e, -7)),
        "U256" => wire(e, U256::from_u32(e, 7)),
        "Timepoint" => wire(e, Timepoint::from_unix(e, 1)),
        "Duration" => wire(e, Duration::from_seconds(e, u64::MAX)),
        "Error" => ScVal::Error(ScError::Storage(ScErrorCode::MissingValue)),
        _ => return values,
    };
    values.push(other);
    values
}

fn operation_cases(pair: &Pair, src: &str, rhs: &str) -> Vec<(ScVal, bool)> {
    if rhs == "-" {
        let mut inputs = valid(pair, src);
        if src == "Vec<u32>" {
            inputs.extend([words(0), words(1), words(2)]);
        }
        return inputs.into_iter().map(|v| (v, true)).collect();
    }
    let left = operands(pair, src);
    let right = operands(pair, rhs);
    let mut inputs = Vec::new();
    for a in left {
        for b in &right {
            let values = vec![a.clone(), b.clone()];
            inputs.push((ScVal::Vec(Some(values.try_into().unwrap())), true));
        }
    }
    inputs
}

fn format_cases(pair: &Pair, src: &str) -> Vec<(ScVal, bool)> {
    let e = pair.env();
    let mut inputs = operands(pair, src);
    match src {
        "Bytes" => {
            for n in [0, 1, 255, 256, 257, 513, 1025] {
                let bytes = (0..n).map(|i| i as u8).collect::<Vec<_>>();
                inputs.push(wire(e, Bytes::from_slice(e, &bytes)));
            }
        }
        "Val" => {
            for sample in [
                "Symbol",
                "I256",
                "U256",
                "i64",
                "u64",
                "Address",
                "Timepoint",
                "String",
                "Duration",
                "Map<u32, i32>",
                "MuxedAddress",
                "Bytes",
                "u32",
                "i32",
                "i128",
                "u128",
                "bool",
                "Error",
            ] {
                inputs.extend(operands(pair, sample));
            }
        }
        "ContractContext" | "CreateContractWithConstructorHostFnContext" | "Context" => {
            let owner = pair.rust.address.clone();
            let args = (7u32, Bytes::from_slice(e, b"a"), owner.clone(), u64::MAX).into_val(e);
            let call = ContractContext {
                contract: owner.clone(),
                fn_name: Symbol::new(e, "post_deposit"),
                args,
            };
            let create = CreateContractWithConstructorHostFnContext {
                executable: ContractExecutable::Wasm(BytesN::from_array(e, &[0x49; 32])),
                salt: BytesN::from_array(e, &[0xff; 32]),
                constructor_args: (owner, Bytes::new(e), i128::MIN).into_val(e),
            };
            match src {
                "Context" => {
                    inputs.push(wire(e, Context::Contract(call)));
                    inputs.push(wire(e, Context::CreateContractWithCtorHostFn(create)));
                }
                "ContractContext" => inputs.push(wire(e, call)),
                _ => inputs.push(wire(e, create)),
            }
        }
        "Map<u32, i32>" => {
            let entries = soroban_sdk::Map::<Val, i32>::from_array(
                e,
                [(false.into_val(e), 32i32), (7u32.into_val(e), 48i32)],
            );
            inputs.push(wire(e, entries));
            inputs.push(wire(e, soroban_sdk::Map::<u32, i32>::new(e)));
            inputs.push(wire(e, soroban_sdk::map![e, (7u32, false)]));
        }
        "Vec<u32>" => {
            inputs.push(words(0));
            inputs.push(ScVal::Vec(Some(
                vec![ScVal::U32(7), ScVal::Bool(false), ScVal::U32(u32::MAX)]
                    .try_into()
                    .unwrap(),
            )));
        }
        _ => {}
    }
    inputs.into_iter().map(|v| (v, true)).collect()
}

#[test]
fn public_sdk_conversions_match_rust() {
    let root = artifacts();
    let mut variants = super::variants::Conversions::default();
    let table = fs::read_to_string(root.join("conversions.tsv")).unwrap();
    let rows: Vec<[&str; 4]> = table
        .lines()
        .map(|row| {
            row.split('\t')
                .collect::<Vec<_>>()
                .try_into()
                .expect("conversion TSV columns")
        })
        .collect();
    let conversions = rows
        .iter()
        .filter(|row| row[1].starts_with("convert_"))
        .count();
    assert_eq!(conversions, 231, "incomplete SDK TryFromVal inventory");
    let traits = rows.iter().filter(|row| row[0].starts_with("cvt")).count();
    let operations = rows.iter().filter(|row| row[0].starts_with("cvop")).count();
    assert_eq!(traits, 86, "incomplete SDK conversion trait inventory");
    assert_eq!(operations, 133, "incomplete SDK operation inventory");
    let formats = rows
        .iter()
        .filter(|row| row[0].starts_with("cvfmt"))
        .count();
    assert_eq!(formats, 35, "incomplete SDK Debug inventory");
    assert_eq!(rows.len(), conversions + traits + operations + formats);
    let mut report = fs::File::create(root.join("conversions.csv")).unwrap();
    writeln!(
        report,
        "guest,method,source,dest,case,converted{}",
        metrics::resources::HEADER
    )
    .unwrap();
    let mut seen = 0;
    let mut sizes = metrics::Inventory::default();
    let mut calls = 0;
    let mut failures = 0;
    for guest in [
        "cv0", "cv1", "cv2", "cv3", "cv4", "cv5", "cv6", "cv7", "cvt0", "cvt1", "cvt2", "cvop0",
        "cvop1", "cvop2", "cvop3", "cvop4", "cvfmt0", "cvfmt1",
    ] {
        let pair = Pair::new(guest);
        sizes.reference(guest);
        // Require the inventory to cover every compiled export exactly once.
        // The Pair constructor independently compares both ABI sections.
        let wasm = fs::read(root.join(format!("rust/reference_{guest}.wasm"))).unwrap();
        let mut exports = soroban_spec::read::from_wasm(&wasm)
            .unwrap()
            .into_iter()
            .filter_map(|item| match item {
                ScSpecEntry::FunctionV0(f) => Some(f.name.0.to_utf8_string().unwrap()),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        assert!(!exports.is_empty(), "{guest} has no conversions");
        for &[name, method, src, dst] in &rows {
            if name != guest {
                continue;
            }
            assert!(
                exports.remove(method),
                "duplicate or absent {guest}.{method}"
            );
            let samples = if guest.starts_with("cvfmt") {
                format_cases(&pair, src)
            } else if guest.starts_with("cvop") {
                operation_cases(&pair, src, dst)
            } else {
                cases(&pair, src, dst)
            };
            assert!(
                samples.iter().any(|(_, ok)| *ok),
                "no positive {src} -> {dst}"
            );
            for (case, (raw, converted)) in samples.into_iter().enumerate() {
                let input = [raw];
                let sdk = pair.rust.simulate(&pair.rust.address, method, &input, None);
                let rt = pair
                    .rattle
                    .simulate(&pair.rattle.address, method, &input, None);
                let reference = pair.rust.call(method, &input);
                let actual = pair.rattle.call(method, &input);
                let label = format!("{guest}.{method} {src} -> {dst} ({input:?})");
                assert_eq!(actual, reference, "{label}");
                let Ok(ScVal::Vec(Some(items))) = &reference else {
                    panic!("{label}: expected an SDK result vector, got {reference:?}");
                };
                assert_eq!(items.0.len(), usize::from(converted), "{label}");
                compare_state(pair.rattle.state(), pair.rust.state());
                if converted && method.starts_with("convert_") {
                    variants.record(src, dst, &input[0], &items.0[0]);
                }
                // A recoverable failure still completes the invocation.
                let fields = metrics::case(&pair, method, true, rt, sdk);
                writeln!(
                    report,
                    "{guest},{method},\"{src}\",\"{dst}\",{case},{converted}{fields}"
                )
                .unwrap();
                calls += 1;
                failures += usize::from(!converted);
            }
            seen += 1;
        }
        assert!(exports.is_empty(), "missing {guest} entries: {exports:?}");
    }
    assert_eq!(seen, rows.len(), "unrecognized conversion guest in table");
    variants.finish();
    sizes.save_sizes();
    metrics::finish_cases(calls);
    assert!(failures > 0, "no recoverable errors exercised");
    println!("Matched {seen} SDK conversion and operation methods on {calls} calls including {failures} recoverable errors");
}
