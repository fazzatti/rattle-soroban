//! SDK Error is an eight-bit tag, a 24-bit type and a 32-bit code.
//! Check the raw Wasm return value before a host interprets an error as
//! invocation failure. The discriminants below come from protocol 30 XDR.
use super::*;
use stellar_xdr::{ScErrorCode, ScErrorType};

fn packed(kind: ScErrorType, code: ScErrorCode) -> BV {
    word(((code as u64) << 32) | ((kind as u64) << 8) | 3)
}

#[test]
fn both_construction_paths_match_every_protocol_type_and_code() {
    // Traverse the union cases in reverse so the branches always differ.
    // ScError::Contract can carry any u32, including values above the enum.
    let choose = BV::new_const("use_union", 64);
    let x = BV::new_const("contract_code", 64);
    let trap = Bool::or(&[choose.bvugt(word(1)), x.extract(31, 0).ne(u32v(4))]);
    let kinds = ScErrorType::VARIANTS;
    let codes = ScErrorCode::VARIANTS;
    for (kind, union_kind) in kinds.into_iter().zip(kinds.into_iter().rev()) {
        assert_ne!(kind, union_kind);
        for (code, union_code) in codes.into_iter().zip(codes.into_iter().rev()) {
            let (ty, name) = (kind.name(), code.name());
            let variant = union_kind.name();
            let expected = packed(kind, code);
            let (payload, union) = if union_kind == ScErrorType::Contract {
                ("x".into(), x.extract(63, 32).concat(u32v(3)))
            } else {
                (
                    format!("ScErrorCode::{}", union_code.name()),
                    packed(union_kind, union_code),
                )
            };
            let bytes = compile(
                "via_union:bool,x:u32",
                "Error",
                &format!(
                    "if via_union {{
                   Error::from_scerror(ScError::{variant}({payload}))
                 }} else {{
                   Error::from_type_and_code(ScErrorType::{ty},ScErrorCode::{name})
                 }}"
                ),
            );
            prove(
                &format!("Error {ty} {name} constructors"),
                &bytes,
                &[choose.clone(), x.clone()],
                Outcome {
                    word: choose.eq(word(1)).ite(&union, &expected),
                    trap: trap.clone(),
                },
            );
        }
    }
}

#[test]
fn observers_select_their_field_for_every_incoming_error_word() {
    // The SDK wrapper conversion checks only the tag. ScError conversion
    // and Val::is_good additionally validate discriminants.
    let e = BV::new_const("incoming_error", 64);
    let major = e.extract(63, 32);
    let minor = e.extract(31, 8);
    let check = |expr: &str, output: &str, expected: BV| {
        prove(
            &format!("Error {expr}"),
            &compile("e:Error", output, expr),
            std::slice::from_ref(&e),
            Outcome {
                word: expected,
                trap: e.extract(7, 0).ne(BV::from_u64(3, 8)),
            },
        );
    };
    check("e.get_code()", "u32", major.concat(u32v(4)));
    check("e.to_val().get_tag()", "u32", word((3u64 << 32) | 4));
    check("e.to_val().is_object()", "bool", word(0));
    for kind in ScErrorType::VARIANTS {
        check(
            &format!("e.is_type(ScErrorType::{})", kind.name()),
            "bool",
            flag(minor.eq(BV::from_u64(kind as u64, 24)), 64),
        );
    }
    for code in ScErrorCode::VARIANTS {
        check(
            &format!("e.is_code(ScErrorCode::{})", code.name()),
            "bool",
            flag(major.eq(u32v(code as u32)), 64),
        );
    }
}

fn selected(output: &str, expr: &str) -> Vec<u8> {
    compile(
        "x:u32",
        output,
        &format!(
            "let e = if x == 9 {{
            Error::from_type_and_code(ScErrorType::Value, ScErrorCode::UnexpectedSize)
        }} else {{
            Error::from_contract_error(x)
        }};
        {expr}"
        ),
    )
}

fn request(x: &BV) -> Outcome {
    let code = x.extract(63, 32);
    Outcome {
        word: code.eq(u32v(9)).ite(
            &packed(ScErrorType::Value, ScErrorCode::UnexpectedSize),
            &code.concat(u32v(3)),
        ),
        trap: x.extract(31, 0).ne(u32v(4)),
    }
}

#[test]
fn local_construction_keeps_the_entire_contract_code_and_error_type() {
    let x = BV::new_const("input", 64);
    prove(
        "Error arbitrary contract code",
        &compile(
            "x:u32",
            "Error",
            "soroban_sdk::Error::from_contract_error(x)",
        ),
        std::slice::from_ref(&x),
        Outcome {
            word: x.extract(63, 32).concat(u32v(3)),
            trap: x.extract(31, 0).ne(u32v(4)),
        },
    );
    prove(
        "Error selected word",
        &selected("Error", "e"),
        std::slice::from_ref(&x),
        request(&x),
    );
    let nine = x.extract(63, 32).eq(u32v(9));
    for (expr, output, expected) in [
        ("e.get_code()", "u32", x.clone()),
        (
            "e.is_type(ScErrorType::Value)",
            "bool",
            flag(nine.clone(), 64),
        ),
        (
            "e.is_type(ScErrorType::Contract)",
            "bool",
            flag(nine.not(), 64),
        ),
        (
            "e.is_code(ScErrorCode::UnexpectedSize)",
            "bool",
            flag(nine, 64),
        ),
        (
            "e.is_code(ScErrorCode::UnexpectedType)",
            "bool",
            flag(x.extract(63, 32).eq(u32v(8)), 64),
        ),
    ] {
        prove(
            &format!("Error local {expr}"),
            &selected(output, expr),
            std::slice::from_ref(&x),
            Outcome {
                word: expected,
                trap: x.extract(31, 0).ne(u32v(4)),
            },
        );
    }
}

#[test]
fn changing_only_the_type_from_value_to_auth_has_a_replayable_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let original = selected("Error", "e");
    let mut sites = Vec::new();
    for item in Parser::new(0).parse_all(&original) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (Operator::I64Const { value }, offset) = op.unwrap() else {
                    continue;
                };
                if value as u32 == ((8 << 8) | 3) {
                    sites.push(offset + 2);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let mut changed = original.clone();
    // Bit eight occupies bit one of the second signed LEB payload byte.
    changed[sites[0]] ^= 2;
    let x = BV::new_const("mutant_input", 64);
    let actual = Module::parse(&changed).run("run", std::slice::from_ref(&x));
    let solver = solver_for(inequivalence(actual, request(&x)));
    assert_eq!(solver.check(), SatResult::Sat);
    let witness = solver
        .get_model()
        .unwrap()
        .eval(&x, true)
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(witness, (9 << 32) | 4);
    let replay = |bytes: &[u8]| {
        let engine = wasmi::Engine::default();
        let module = wasmi::Module::new(&engine, bytes).unwrap();
        let mut store = wasmi::Store::new(&engine, ());
        let instance = wasmi::Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
        run.call(&mut store, witness as i64).unwrap() as u64
    };
    assert_eq!(replay(&original), (9 << 32) | (8 << 8) | 3);
    assert_eq!(replay(&changed), (9 << 32) | (9 << 8) | 3);
}

#[test]
fn owned_and_borrowed_xdr_conversions_preserve_every_contract_code() {
    let x = BV::new_const("wire_contract_code", 64);
    let kind = x.extract(31, 0);
    let code = x.extract(63, 32);
    for (ty, body) in [
        ("Val", "Val::from(ScError::Contract(x))"),
        ("Val", "Val::from(&ScError::Contract(x))"),
        (
            "Val",
            "let word: Val = From::from(ScError::Contract(x)); word",
        ),
        ("Error", "Error::from(ScError::Contract(x))"),
    ] {
        prove(
            &format!("XDR {body}"),
            &compile("x:u32", ty, body),
            std::slice::from_ref(&x),
            Outcome {
                word: code.concat(u32v(3)),
                trap: kind.ne(u32v(4)),
            },
        );
    }
}

#[test]
fn xdr_failure_adapters_follow_protocol_discriminants() {
    for (fixture, ty, code) in [
        ("Invalid", ScErrorType::Value, ScErrorCode::InvalidInput),
        ("Unsupported", ScErrorType::Value, ScErrorCode::InvalidInput),
        (
            "LengthExceedsMax",
            ScErrorType::Value,
            ScErrorCode::InvalidInput,
        ),
        (
            "LengthMismatch",
            ScErrorType::Value,
            ScErrorCode::InvalidInput,
        ),
        (
            "NonZeroPadding",
            ScErrorType::Value,
            ScErrorCode::InvalidInput,
        ),
        (
            "DepthLimitExceeded",
            ScErrorType::Context,
            ScErrorCode::ExceededLimit,
        ),
        (
            "LengthLimitExceeded",
            ScErrorType::Context,
            ScErrorCode::ExceededLimit,
        ),
    ] {
        for (body, expected) in [
            (
                format!("Error::from(xdr::Error::{fixture})"),
                packed(ty, code),
            ),
            (
                format!("Error::from(ConversionError::from(xdr::Error::{fixture}))"),
                packed(ScErrorType::Value, ScErrorCode::UnexpectedType),
            ),
        ] {
            prove(
                &format!("XDR {body}"),
                &compile("", "Error", &body),
                &[],
                Outcome {
                    word: expected,
                    trap: Bool::from_bool(false),
                },
            );
        }
    }
}

#[test]
fn indexed_xdr_names_have_the_same_discriminants_as_the_protocol() {
    for (i, ty) in ScErrorType::VARIANTS.iter().enumerate() {
        for (j, code) in ScErrorCode::VARIANTS.iter().enumerate() {
            let body = format!("Error::from((ScError::VARIANTS[{i}], ScErrorCode::VARIANTS[{j}]))");
            prove(
                &format!("XDR positions {i}, {j}"),
                &compile("", "Error", &body),
                &[],
                Outcome {
                    word: packed(*ty, *code),
                    trap: Bool::from_bool(false),
                },
            );
        }
    }
}
