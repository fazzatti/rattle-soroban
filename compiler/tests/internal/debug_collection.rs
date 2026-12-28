//! Exact formatter loops exercise the source and lifted proof paths.
use super::*;

fn sample(ty: &str) -> String {
    format!(
        r#"#![dialect(Rust)]
#![soroban]
extern crate alloc;
use soroban_sdk::*;
#[contract]
pub struct Demo;
#[contractimpl]
impl Demo {{
pub fn show(e: Env, item: {ty}) -> Bytes reads {{}} {{
    let text = alloc::format!("{{:?}}", item);
    Bytes::from_slice(&e, text.as_bytes())
}}
}}"#
    )
}

fn verify(src: &str) -> Res<()> {
    let plain = crate::compile_unverified(src)?;
    let built = crate::compile(src, true)?;
    assert_eq!(plain.wasm, built.wasm);
    crate::verifier::verify(&built.wasm, &built.checks.unwrap().contracts, None)
        .map_err(solve::explain)
}

#[test]
fn pure_collection_formatters_run_both_proofs() {
    for ty in [
        "Vec<Val>",
        "Vec<u32>",
        "Map<u32, i32>",
        "Map<u32, Val>",
        "Vec<u64>",
        "Vec<i64>",
        "Vec<u128>",
        "Vec<i128>",
        "Map<u64, i64>",
        "Map<i128, u128>",
    ] {
        let src = sample(ty);
        let p = crate::soroban::build(&src).unwrap();
        // Vec<Val> performs a bulk read before allocating bytes. Other
        // collections still use typed cursor loops with four obligations.
        if ty == "Vec<Val>" {
            assert!(p.methods[0].code.iter().any(|step| matches!(
                step,
                Step::Call(Call {
                    op: Op::Render(Render::ValList),
                    ..
                })
            )));
        } else {
            assert_eq!(induction(&p, &p.methods[0]).unwrap().len(), 4);
        }
        verify(&src).unwrap();
        let empty = src.replace(
            "reads {}",
            "reads {} ensures { if item.len() == 0 { result.len() == 5 } else { true } }",
        );
        verify(&empty).unwrap();
        assert!(verify(&empty.replace("== 5", "== 4"))
            .unwrap_err()
            .contains("ensures"));
    }
}

#[test]
fn generated_guests_keep_a_singleton_reply_across_debug_records_and_collection_variants() {
    for ty in [
        "Vec<u32>",
        "Map<u32, i32>",
        "Vec<u64>",
        "Vec<i128>",
        "Map<u64, i64>",
        "auth::ContractContext",
        "auth::Context",
        "auth::CreateContractWithConstructorHostFnContext",
    ] {
        let src = format!(
            r#"#![dialect(Rust)]
#![soroban]
extern crate alloc;
use soroban_sdk::*;
#[contract]
pub struct Demo;
#[contractimpl]
impl Demo {{
pub fn show(e: Env, raw: Val) -> Vec<Val> reads {{}} ensures {{ result.len() == 1 }} {{
    let item: {ty} = FromVal::from_val(&e, &raw);
    let text = alloc::format!("{{:?}}", item);
    let bytes = Bytes::from_slice(&e, text.as_bytes());
    Vec::<Val>::from_array(&e, [bytes.into_val(&e)])
}}
}}"#
        );
        verify(&src).unwrap_or_else(|why| panic!("{ty} {why}"));
        let why = verify(&src.replace("== 1", "== 2")).unwrap_err();
        assert!(why.contains("ensures"), "{ty} {why}");
    }
}

#[test]
fn operands_execute_once_and_conditional_formatters_have_separate_state() {
    let src = r#"#![dialect(Rust)]
#![soroban]
extern crate alloc;
use soroban_sdk::*;
#[contract]
pub struct Demo;
#[contractimpl]
impl Demo {
pub fn show(item: Vec<u32>, use_vector: bool, map: Map<u32, i32>) -> u32
    reads {}
    ensures { result == if use_vector { item.len() + 1 } else { item.len() } }
{
    let mut input = item.clone();
    let _text = if use_vector {
        alloc::format!("{0:?}/{0:?}", { input.push_back(7u32); input.clone() })
    } else {
        alloc::format!("{map:?}")
    };
    input.len()
}
}"#;
    verify(src).unwrap();
    assert!(verify(&src.replace("+ 1", "+ 2"))
        .unwrap_err()
        .contains("ensures"));
    let p = crate::soroban::build(src).unwrap();
    let m = &p.methods[0];
    assert_eq!(plans(&p, m).unwrap().len(), 3);
    assert_eq!(induction(&p, m).unwrap().len(), 4);
}

#[test]
fn no_vacuous_witness_or_success_assumed_for_a_skipped_prefix() {
    let src = sample("Vec<u32>");
    for guard in ["assert!(item.len()>1);", "assert!(false);"] {
        let err = verify(&src.replace("let text", &format!("{guard} let text"))).unwrap_err();
        assert!(err.contains("fold witness"), "{err}");
    }
    let total = src.replace("reads {}", "requires { true } reads {}");
    let err = verify(&total).unwrap_err();
    assert!(err.contains("preconditions"), "{err}");
    let modified = src.replace(
        "let text",
        "e.storage().instance().set(&1u32,&2u32);let text",
    );
    let err = verify(&modified).unwrap_err();
    assert!(err.contains("modifies"), "{err}");
}

fn reject(mutate: impl FnOnce(&mut Method, usize, u32)) {
    let mut p = crate::soroban::build(&sample("Map<u32,i32>")).unwrap();
    let s = plans(&p, &p.methods[0]).unwrap()[0].source;
    let m = &mut p.methods[0];
    let at = m
        .code
        .iter()
        .position(|step| matches!(step, Step::While(..)))
        .unwrap();
    mutate(m, at, s);
    let m = &p.methods[0];
    assert!(plans(&p, m).is_none());
    assert!(induction(&p, m).unwrap().is_empty());
}

fn loop_body(m: &mut Method, at: usize) -> &mut Code {
    let Step::While(_, body) = &mut m.code[at] else {
        unreachable!()
    };
    body
}

#[test]
fn mutations_to_initial_state_position_order_increment_and_frame_are_not_summarized() {
    reject(|m, at, _| m.code[at - 9] = Step::Get(0));
    reject(|m, at, _| m.code[at - 10] = Step::Drop);
    reject(|m, at, _| m.code[at + 1] = Step::Return);
    reject(|m, _, s| m.locals[s as usize + 3] = Ty::Bytes);
    reject(|m, at, s| loop_body(m, at)[0] = Step::Get(s + 1));
    reject(|m, at, _| loop_body(m, at)[0] = Step::Drop);
    reject(|m, at, _| {
        let Step::While(test, _) = &mut m.code[at] else {
            unreachable!()
        };
        test.swap(0, 1);
    });
    reject(|m, at, _| loop_body(m, at).swap(2, 6));
    reject(|m, at, s| loop_body(m, at)[5] = Step::Get(s + 1));
    reject(|m, at, s| loop_body(m, at).insert(4, Step::Set(s)));
    reject(|m, at, _| loop_body(m, at).push(Step::Return));
    reject(|m, at, _| {
        let body = loop_body(m, at);
        let one = body.len() - 4;
        body[one] = Expr::literal(Ty::U32, 0).code.remove(0);
    });
    reject(|m, at, _| {
        let body = loop_body(m, at);
        let Step::If(yes, _) = body
            .iter_mut()
            .rfind(|s| matches!(s, Step::If(..)))
            .unwrap()
        else {
            unreachable!()
        };
        for step in yes {
            if let Step::Call(Call {
                op: Op::Render(Render::Decimal { signed }),
                ..
            }) = step
            {
                *signed = !*signed;
            }
        }
    });
}

#[test]
fn private_temporaries_cannot_escape_even_through_nested_control_flow() {
    reject(|m, _, s| m.code.push(Step::Block(vec![Step::Get(s + 4)])));
    reject(|m, _, s| m.code.push(Step::If(vec![], vec![Step::Get(s + 5)])));
    reject(|m, _, s| {
        m.code
            .push(Step::Bounded(vec![], vec![Step::Set(s + 6)], 1))
    });
    let mut p = crate::soroban::build(&sample("Vec<u32>")).unwrap();
    let m = &mut p.methods[0];
    assert!(shape::recognize(m, &m.code, 0, 1).is_none());
    m.code = vec![Step::Block(std::mem::take(&mut m.code))];
    assert_eq!(induction(&p, &p.methods[0]).unwrap().len(), 4);
    Execution::run(&p, &p.methods[0], None).unwrap();
    let synthetic = p.methods[0].clone();
    let why = Execution::run(&p, &synthetic, None).err().unwrap();
    assert!(why.contains("finite loop bound"), "{why}");
}

#[test]
fn broader_type_and_error_forms_are_not_treated_as_scalar_formatter_loops() {
    for ty in ["Vec<bool>", "Map<i32, Symbol>"] {
        let why = verify(&sample(ty)).unwrap_err();
        assert!(why.contains("finite loop bound"), "{ty} {why}");
    }
    let why = crate::compile_unverified(&sample("Vec<(u32, u32)>"))
        .err()
        .unwrap();
    assert!(why.contains("unsupported guest Debug collection"), "{why}");
}

#[test]
fn malformed_arguments_fail_before_a_collection_formatter_is_emitted() {
    let src = sample("Vec<i64>").replace(r#""{:?}", item"#, r#""{:?}",, item"#);
    let why = crate::compile_unverified(&src).err().unwrap();
    assert!(why.contains("expected an expression"), "{why}");
}

#[test]
fn wide_error_shapes_and_value_types_are_distinct_in_both_passes() {
    for ty in ["Vec<u64>", "Map<u64, i64>"] {
        let mut p = crate::soroban::build(&sample(ty)).unwrap();
        let method = &mut p.methods[0];
        let at = method
            .code
            .iter()
            .position(|s| matches!(s, Step::While(..)))
            .unwrap();
        let body = loop_body(method, at);
        let Step::If(_, failure) = body
            .iter_mut()
            .rfind(|s| matches!(s, Step::If(..)))
            .unwrap()
        else {
            unreachable!()
        };
        let Step::Call(Call {
            op: Op::Data(bytes),
            ..
        }) = &mut failure[0]
        else {
            unreachable!()
        };
        bytes[4] = b'X';
        assert!(plans(&p, &p.methods[0]).is_none());
        let err = Execution::run(&p, &p.methods[0], None).err().unwrap();
        assert!(err.contains("finite loop bound"), "{err}");
    }
    let src = sample("u128")
        .replace("item: u128", "item: u128, b:i128, c:u64, d:i64")
        .replace("\"{:?}\", item", "\"{item}|{b:?}|{c}|{d:?}\"");
    verify(&src).unwrap();
}
