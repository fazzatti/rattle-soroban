//! Intersect tag information across source edges. No untrusted use of
//! a shared adapter may be strengthened by its other callers.
use super::*;

fn call(op: Op, args: Vec<Ty>) -> Step {
    Step::Call(Call {
        op,
        args,
        ret: Ty::U32,
    })
}
fn add() -> Call {
    Call {
        op: Op::Arithmetic("+".into()),
        args: vec![Ty::U32, Ty::U32],
        ret: Ty::U32,
    }
}
fn load(i: u32) -> Code {
    vec![Step::Get(i), call(Op::Check, vec![Ty::U32]), Step::Set(i)]
}
fn usage(code: Code) -> bool {
    let mut known = BTreeMap::new();
    observe(&code, &mut Slots::new(), &mut known);
    known[&add()].1
}
#[test]
fn unknown_inputs_do_not_inherit_a_previous_tag() {
    let mut prefix = load(0);
    prefix.extend(load(1));
    let read = vec![Step::Get(0), Step::Get(1), Step::Call(add())];
    let raw = vec![Step::Get(2), Step::Set(0)];
    let mut mixed = prefix.clone();
    mixed.extend(read.clone());
    mixed.push(Step::Drop);
    mixed.extend(raw.clone());
    mixed.extend(read.clone());
    assert!(!usage(mixed));

    let arm = |mut v: Code| {
        v.push(call(Op::Literal("0".into()), vec![]));
        v
    };
    for (yes, no, ok) in [
        (arm(load(0)), arm(load(1)), true),
        (arm(raw.clone()), arm(load(0)), false),
    ] {
        let mut code = prefix.clone();
        code.extend([Step::Get(3), Step::If(yes, no), Step::Drop]);
        code.extend(read.clone());
        assert_eq!(usage(code), ok);
    }

    let mut trip = read.clone();
    trip.push(Step::Drop);
    trip.extend(raw.clone());
    for loop_ in [
        Step::Bounded(vec![Step::Get(3)], arm(trip.clone()), 2),
        Step::While(vec![Step::Get(3)], arm(trip.clone())),
    ] {
        let mut inside = prefix.clone();
        inside.push(loop_);
        assert!(!usage(inside));
    }
    let mut block = prefix.clone();
    block.extend([Step::Block(arm(raw)), Step::Drop]);
    block.extend(read.clone());
    assert!(!usage(block));
    prefix.extend([
        Step::Get(0),
        Step::Invoke("private".into()),
        Step::Get(1),
        Step::Call(add()),
    ]);
    assert!(!usage(prefix));
}

#[test]
fn a_loop_tag_requires_a_canonical_preheader_and_all_writes() {
    let add_step = [Step::Get(0), Step::Get(1), Step::Call(add()), Step::Set(0)];
    let value = call(Op::Literal("5".into()), vec![]);
    let run = |write: Code, canonical: bool, expect: bool| {
        let mut code = if canonical { load(0) } else { vec![] };
        code.extend(load(1));
        let mut body = add_step.to_vec();
        body.extend(write);
        body.push(value.clone());
        code.push(Step::While(vec![Step::Get(2)], body));
        assert_eq!(usage(code), expect);
    };
    run(vec![], true, true);
    run(vec![], false, false);
    let mut bad = vec![Step::Get(3), Step::Set(0), value.clone()];
    run(
        vec![
            Step::Get(2),
            Step::If(vec![value.clone()], bad.clone()),
            Step::Drop,
        ],
        true,
        false,
    );
    bad[0] = call(Op::Literal("0".into()), vec![]);
    run(vec![Step::Block(bad), Step::Drop], true, true);
    run(
        vec![
            Step::Get(3),
            call(Op::Representation, vec![Ty::U32]),
            Step::Set(0),
        ],
        true,
        false,
    );
    run(
        vec![
            Step::Bounded(
                vec![Step::Get(2)],
                vec![Step::Get(3), Step::Set(1), value.clone()],
                1,
            ),
            Step::Drop,
        ],
        true,
        false,
    );
    for (other, ok) in [(value.clone(), true), (Step::Get(3), false)] {
        let mut code = load(1);
        code.extend([
            Step::Get(2),
            Step::If(vec![value.clone()], vec![other]),
            Step::Get(1),
            Step::Call(add()),
        ]);
        assert_eq!(usage(code), ok);
    }
}

#[test]
fn specialized_word_operations_keep_the_tag_and_clamp_only_on_overflow() {
    use wasmi::{Engine, Linker, Module, Store};
    let p = crate::soroban::build(
        r"#![dialect(Rust)]
#![soroban]
#[contract] pub fn mask(a:u32,b:u32)->u32 { a & b }
#[contract] pub fn union_bits(a:u32,b:u32)->u32 { a | b }
#[contract] pub fn flip(a:u32,b:u32)->u32 { a ^ b }
#[contract] pub fn sum(a:u32,b:u32)->u32 { a.saturating_add(b) }
#[contract] pub fn diff(a:u32,b:u32)->u32 { a.saturating_sub(b) }
#[contract] pub fn signed(a:i32,b:i32)->i32 { a.saturating_add(b) }
#[contract] pub fn signed_diff(a:i32,b:i32)->i32 { a.saturating_sub(b) }
#[contract] pub fn plus(a:i32,b:i32)->i32 { a + b }
#[contract] pub fn minus(a:i32,b:i32)->i32 { a - b }",
    )
    .unwrap();
    let engine = Engine::default();
    let bytes = emit(&p).unwrap();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let word = |v: u32, tag: i64| (i64::from(v) << 32) | tag;
    for (a, b) in [
        (0u32, 1u32),
        (3, 2),
        (u32::MAX, 2),
        (i32::MAX as u32, 1),
        (i32::MIN as u32, u32::MAX),
        (i32::MAX as u32, u32::MAX),
        (i32::MIN as u32, 1),
    ] {
        for (name, tag, expected) in [
            ("mask", 4, a & b),
            ("union_bits", 4, a | b),
            ("flip", 4, a ^ b),
            ("sum", 4, a.saturating_add(b)),
            ("diff", 4, a.saturating_sub(b)),
            ("signed", 5, (a as i32).saturating_add(b as i32) as u32),
            ("signed_diff", 5, (a as i32).saturating_sub(b as i32) as u32),
        ] {
            let op = instance
                .get_typed_func::<(i64, i64), i64>(&store, name)
                .unwrap();
            let args = (word(a, tag), word(b, tag));
            assert_eq!(
                op.call(&mut store, args).unwrap(),
                word(expected, tag),
                "{name} {a} {b}"
            );
            assert!(op.call(&mut store, (args.0 | 256, args.1)).is_err());
        }
        // The ordinary signed operators trap on the same inputs where
        // saturating operations return the nearest endpoint.
        for (name, expected) in [
            ("plus", (a as i32).checked_add(b as i32)),
            ("minus", (a as i32).checked_sub(b as i32)),
        ] {
            let op = instance
                .get_typed_func::<(i64, i64), i64>(&store, name)
                .unwrap();
            let actual = op.call(&mut store, (word(a, 5), word(b, 5)));
            match expected {
                Some(value) => assert_eq!(actual.unwrap(), word(value as u32, 5), "{name} {a} {b}"),
                None => assert!(actual.is_err(), "{name} {a} {b}"),
            }
        }
    }
}

#[test]
fn direct_and_indirect_adapter_uses_stay_distinct() {
    let mut p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn both(a:u32,b:u32)->u32 { a+b }",
    )
    .unwrap();
    let mut layout = Layout::default();
    let i = layout.intern(Helper::Typed(add()));
    let unchanged = || Adapter {
        ops: vec![I::Unreachable],
        locals: 1,
        ..Adapter::default()
    };
    for (op, tag) in [("*", 4), ("saturating_add", 1)] {
        let mut fallback = unchanged();
        specialize(&mut fallback, op, tag);
        assert_eq!(fallback.locals, 1);
        assert!(matches!(fallback.ops.as_slice(), [I::Unreachable]));
    }
    let mut adapters = vec![unchanged()];
    refine(&p, &layout, &mut adapters);
    assert_eq!(adapters[0].locals, 0);
    assert!(matches!(adapters[0].ops[0], G(0)));
    let mut shared = vec![
        unchanged(),
        Adapter {
            checks: vec![(0, i)],
            ..Adapter::default()
        },
    ];
    refine(&p, &layout, &mut shared);
    assert!(matches!(shared[0].ops.as_slice(), [I::Unreachable]));
    let mut opaque = vec![unchanged()];
    opaque[0].dynamic.push(0);
    refine(&p, &layout, &mut opaque);
    assert_eq!(opaque[0].locals, 1);

    let before = p.methods.clone();
    let (bytes, _) = encode(&p).unwrap();
    decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, before[0].code);
}
