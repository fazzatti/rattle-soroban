//! Test dataflow on both branches and malformed candidates without relying
//! on an optimizer selecting a particular plan for malformed source.
use super::*;

fn row() -> Ty {
    Ty::Array(Box::new(Ty::U32), 2)
}
fn types() -> Vec<Ty> {
    vec![Ty::U32, Ty::U32, row(), Ty::Bool]
}
fn call(op: Op, args: Vec<Ty>, ret: Ty) -> Step {
    Step::Call(Call { op, args, ret })
}
fn pack() -> Code {
    let v = Ty::Vec(Box::new(Ty::U32));
    vec![
        Get(0),
        Get(1),
        call(Op::Pack(vec![]), vec![Ty::U32; 2], v.clone()),
        call(Op::Representation, vec![v], row()),
        Set(2),
    ]
}
fn get(i: &str) -> Code {
    vec![
        Get(2),
        call(Op::Literal(i.into()), vec![], Ty::U32),
        call(Op::Host("vec_get".into()), vec![row(), Ty::U32], Ty::U32),
    ]
}
fn run(tail: Code) -> Code {
    let mut code = pack();
    let n = code.len();
    code.extend(tail);
    walk(
        &mut code,
        &mut Rows::new(),
        &types(),
        &Space::default(),
        true,
    );
    code.split_off(n)
}

#[test]
fn the_owner_and_the_requested_word_must_both_remain_live() {
    let first = get("0");
    let second = get("1");
    assert_eq!(run(first.clone()), [Get(0)]);
    for write in [
        vec![Get(1), Set(0)],
        vec![Get(2), Set(2)],
        vec![Step::Block(vec![Get(1), Set(0)])],
        vec![Get(3), Step::If(vec![Get(1), Set(0)], vec![])],
        vec![Get(3), Step::If(vec![], vec![Get(0), Set(1)])],
        vec![Step::While(vec![], vec![])],
        vec![Step::Bounded(vec![], vec![], 2)],
    ] {
        let code = [write, first.clone()].concat();
        assert_eq!(run(code.clone()), code);
    }
    let mut tail = vec![
        Get(3),
        Step::If(first.clone(), second.clone()),
        Step::Drop,
        Get(1),
        Set(0),
    ];
    tail.extend(second);
    assert_eq!(
        run(tail),
        [
            Get(3),
            Step::If(vec![Get(0)], vec![Get(1)]),
            Step::Drop,
            Get(1),
            Set(0),
            Get(1)
        ]
    );
    // The same side-effect must still occur when the read is forwarded.
    assert_eq!(
        run(vec![
            Get(3),
            Step::If(vec![Get(1), Set(0), Get(0)], get("0"))
        ]),
        [Get(3), Step::If(vec![Get(1), Set(0), Get(0)], vec![Get(0)])]
    );
}

#[test]
fn a_second_branch_after_both_sources_expire_keeps_the_original_loads() {
    // The loop can reassign both inputs. Neither arm may pick up the
    // stale row bindings from before the loop, even on a zero trip.
    let tail = vec![
        Step::Bounded(vec![Get(3)], vec![Get(1), Set(0)], 1),
        Get(3),
        Step::If(get("0"), get("1")),
    ];
    assert_eq!(run(tail.clone()), tail);
}

#[test]
fn constructor_check_includes_every_operand_type_and_immediate_producer() {
    let mut code = pack();
    assert_eq!(
        packed(&code[..4], &types(), 2).unwrap().1,
        [Some(0), Some(1)]
    );
    code[0] = call(Op::Literal("3".into()), vec![], Ty::U32);
    assert_eq!(packed(&code[..4], &types(), 2).unwrap().1, [None, Some(1)]);
    for k in 0..7 {
        let mut code = code.clone();
        match k {
            0 => code[0] = Get(3),
            1 => code[0] = Step::Invoke("value".into()),
            2 => code[1] = Get(2),
            3 => code[2] = call(Op::Pack(vec![]), vec![], Ty::U32),
            4 => code[3] = call(Op::Representation, vec![row()], row()),
            5 => code[0] = call(Op::Literal("1".into()), vec![], Ty::I32),
            _ => code[0] = call(Op::Host("sequence".into()), vec![], Ty::U32),
        }
        assert!(packed(&code[..4], &types(), 2).is_none());
    }
    assert!(packed(&code[..4], &types(), 0).is_none());
    // The destination slot may not exist in a malformed assignment.
    assert!(packed(&code[..4], &types(), 4).is_none());
    assert!(packed(&code[1..4], &types(), 2).is_none());
    assert!(packed(&code[..2], &types(), 2).is_none());
}

#[test]
fn never_replace_dynamic_bounds_checks_or_loads_with_a_different_result_type() {
    for i in ["-", "2", "4294967296"] {
        assert_eq!(run(get(i)), get(i));
    }
    for i in 0..7 {
        let mut code = get("0");
        let [_, Step::Call(index), Step::Call(read)] = code.as_mut_slice() else {
            unreachable!()
        };
        match i {
            0 => index.ret = Ty::I32,
            1 => index.op = Op::Check,
            2 => read.op = Op::Host("bytes_get".into()),
            3 => read.ret = Ty::I32,
            4 => read.args[0] = Ty::Array(Box::new(Ty::U32), 3),
            5 => index.args.push(Ty::U32),
            _ => code[1] = Get(0),
        }
        assert_eq!(run(code.clone()), code);
    }
    assert_eq!(
        run(vec![Get(3), Step::If(vec![], vec![])]),
        [Get(3), Step::If(vec![], vec![])]
    );
}

#[test]
fn the_general_private_plan_and_a_dominating_constructor_are_required() {
    let mut p = crate::soroban::build(
        r"#![dialect(Rust)]
#![soroban]
#[contract] pub fn run(a:u32,b:u32,n:u32)->u32{
    let mut row=[a,b]; let x=row[1];row[0]=n; x^row[0]
}
#[contract] pub fn plain(a:u32,b:u32)->u32{let row=[a,b];row[1]}
#[contract] pub fn sum(a:u32,b:u32)->u32{a^b}",
    )
    .unwrap();
    crate::soroban::frontend::constants::simplify(&mut p);
    let before = p.methods.clone();
    forward_rows(&mut p);
    assert!(before[0].code.len() >= p.methods[0].code.len() + 2);
    for (m, old) in p.methods[1..].iter().zip(&before[1..]) {
        assert_eq!(m.code, old.code);
    }
    let bytes = emit(&p).unwrap();
    let code = p.methods[0].code.clone();
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, code);
}
