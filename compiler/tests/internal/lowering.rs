//! Exercise both emitter guardrails without weakening the source language.
use super::*;

fn program() -> Program {
    crate::soroban::build("#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn value()->u32{1}")
        .unwrap()
}

#[test]
fn reserve_build_keys_after_decoding_string_escapes() {
    for key in [r"\x72attlever", r"sdk\u{63}ompat"] {
        let source = format!(
            r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::contractmeta;
contractmeta!(key="{key}", val=concat!("o", "ther"));
#[contract] pub fn value()->u32 {{ 1 }}"#,
        );
        let error = crate::soroban::build(&source).err().unwrap();
        assert!(
            error.contains("reserved for automatic Rattle build metadata"),
            "{error}"
        );
    }
}

#[test]
fn signed_tests_and_wide_division_replay_in_a_module_with_metadata() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::contractmeta;
contractmeta!(key="description", val="Signed settlement");
#[contract] pub fn negative(a:i128)->bool {a < 0}
#[contract] pub fn quotient(a:i128,b:i128)->i128 {a / b}
#[contract] pub fn residue(a:i128,b:i128)->i128 {a % b}"#,
    )
    .unwrap();
    crate::soroban::frontend::constants::simplify(&mut p);
    let before = p.methods.clone();
    let (bytes, layout) = encode(&p).unwrap();
    assert!(layout.helpers.contains(&Helper::Div128(Ty::I128)));
    assert!(layout.helpers.iter().any(|h| matches!(
        h,
        Helper::Typed(Call {
            op: Op::Bits(BitOp::Sign { nonnegative: false }),
            ..
        })
    )));
    let metadata = abi::metadata(&p.defs);
    assert!(!metadata.is_empty());
    assert!(bytes.windows(metadata.len()).any(|s| s == metadata));
    lift::decode(&mut p, &bytes).unwrap();
    for (method, expected) in p.methods.iter().zip(before) {
        assert_eq!(method.code, expected.code);
    }
}

#[test]
fn a_proof_only_instruction_cannot_escape_into_the_runtime() {
    let mut p = program();
    p.methods[0].code = vec![Step::Result];
    assert!(emit(&p)
        .unwrap_err()
        .contains("cannot execute a specification"));
}

#[test]
fn malformed_local_indices_are_caught_before_bytes_are_returned() {
    let mut p = program();
    for code in [
        vec![Step::Get(100)],
        vec![Step::Get(100), Step::Drop],
        vec![Step::Set(100), Step::Get(100)],
        vec![Step::If(vec![], vec![Step::Set(100)])],
        vec![Step::While(vec![Step::Get(100)], vec![])],
        vec![Step::Bounded(vec![], vec![Step::Set(100)], 2)],
        vec![Step::Drop],
    ] {
        p.methods[0].code = code;
        assert!(emit(&p).unwrap_err().contains("invalid generated Wasm"));
    }
}

#[test]
fn proof_only_steps_are_rejected_at_any_runtime_depth() {
    let mut p = program();
    for step in [
        Step::Block(vec![Step::Result]),
        Step::If(vec![Step::Response(0)], vec![]),
        Step::If(vec![], vec![Step::Old(vec![])]),
        Step::While(vec![Step::Result], vec![]),
        Step::While(vec![], vec![Step::Result]),
        Step::Bounded(vec![Step::Result], vec![], 4),
        Step::Bounded(vec![], vec![Step::Old(vec![])], 5),
    ] {
        p.methods[0].code = vec![step];
        assert!(emit(&p)
            .unwrap_err()
            .contains("cannot execute a specification"));
    }

    // Corrupt the IR after a private allocation plan has been chosen.
    // Unrolling allocating sites must keep the same rejection.
    let p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn run(n:u32)->u32{ let a=[n,2u32];let b=&a[..];b[0] }",
    ).unwrap();
    let mut space = linear::Space::plan(&p, &p.methods[0]);
    let allocation = Step::Call(Call {
        op: Op::Data(vec![1]),
        args: vec![],
        ret: Ty::Array(Box::new(Ty::U8), 1),
    });
    let nested = vec![Step::While(vec![], vec![Step::Block(vec![allocation])])];
    assert!(allocates(&space, &nested));
    let code = vec![Step::Bounded(vec![Step::Result], nested, 4)];
    let mut layout = Layout::default();
    layout.collect(&code, &space);
    let mut body = locals::Emitter::default();
    let mut labels = Labels::default();
    let err = layout
        .lower(&p, &mut body, &code, 0, &mut labels, &mut space)
        .unwrap_err();
    assert!(err.contains("cannot execute a specification"));
}

#[test]
fn an_affine_allocation_plan_round_trips_as_one_bounded_loop() {
    let mut p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(n:u32)->u32{
            let mut total=0u32;
            #[bounded(20)] for i in 0..n {
                let row=[i,n];
                let view=&row[..];
                total=total.wrapping_add(view[0]);
            }
            total
        }",
    )
    .unwrap();
    let method = &p.methods[0];
    let space = linear::Space::plan(&p, method);
    assert!(space.bytes() > 0);
    let code = method.code.clone();
    let window = method
        .code
        .iter()
        .find_map(|step| match step {
            Step::Bounded(guard, body, 20) if allocates(&space, body) => {
                space.window(0, guard, body, 20)
            }
            _ => None,
        })
        .expect("the private loop must allocate a distinct snapshot each time");
    assert_eq!((window.stride, window.extra), (16, 19));
    let module = emit(&p).unwrap();
    lift::decode(&mut p, &module).unwrap();
    assert_eq!(p.methods[0].code, code);
}
