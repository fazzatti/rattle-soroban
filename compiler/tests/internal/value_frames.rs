use super::*;
use crate::OptimizationGoal;
use adapters::u32val;
use wasmi::{Engine, Linker, Module, Store};
use I::{I64Const as K, LocalGet as G};

fn check() -> Helper {
    Helper::Typed(Call {
        op: Op::Check,
        args: vec![Ty::U32],
        ret: Ty::U32,
    })
}

fn checked_word() -> Adapter {
    Adapter {
        ops: vec![
            G(0),
            I::I32WrapI64,
            I::I32Const(4),
            I::I32Ne,
            I::If(Block::Empty),
            I::Unreachable,
            I::End,
            G(0),
        ],
        ..Adapter::default()
    }
}

#[test]
fn value_frames_charge_all_aliases_and_reject_internal_or_nonlocal_uses() {
    let alias = Helper::Typed(Call {
        op: Op::Convert,
        args: vec![Ty::Val],
        ret: Ty::U32,
    });
    assert!(!repeated_value(&alias, 2));
    for uses in [0, 1, 7, usize::MAX] {
        assert!(!repeated_value(&check(), uses));
    }
    let opt = Ty::Option(Box::new(Ty::U32));
    for (op, args, out) in [
        (Op::Unwrap, vec![opt.clone()], Ty::U32),
        (Op::IsSome, vec![opt.clone()], Ty::Bool),
        (Op::Or, vec![opt, Ty::U32], Ty::U32),
        (Op::Arithmetic("+".into()), vec![Ty::U32; 2], Ty::U32),
    ] {
        assert!(repeated_value(
            &Helper::Typed(Call { op, args, ret: out }),
            2
        ));
    }
    for (count, pinned, dynamic, expected) in [
        (1, false, false, true),
        (5, false, false, true),
        (6, false, false, false),
        (1, true, false, false),
        (1, false, true, false),
    ] {
        let mut layout = Layout {
            helpers: vec![check(), alias.clone()],
            bindings: vec![Binding::Call(0); 2],
            direct: BTreeSet::from([0, 1]),
            retained: vec![0],
            uses: vec![1, count],
            memory_goal: true,
            ..Layout::default()
        };
        if pinned {
            layout.templates.push(Template {
                ops: vec![I::Call(0)],
                bytes: vec![0x10, 0],
            });
        }
        let mut first = checked_word();
        if dynamic {
            first.dynamic.push(2);
        }
        assert_eq!(layout.inline_frames(&[first, checked_word()]), expected);
        assert_eq!(layout.bindings[0], layout.bindings[1]);
        assert_eq!(layout.retained.is_empty(), expected);
    }
}

#[test]
fn older_guard_reservations_take_precedence_and_short_copies_win_ties_on_cost() {
    // An unframed sequence of n add-immediates costs 2 * (3n + 4)
    // across both uses. Nineteen 80-byte reservations leave 16 bytes.
    let body = |n: usize| Adapter {
        ops: std::iter::once(G(0))
            .chain((0..n).flat_map(|_| [K(1), I::I64Add]))
            .collect(),
        ..Adapter::default()
    };
    let mut layout = Layout {
        memory_goal: true,
        ..Layout::default()
    };
    let mut bodies = vec![];
    let mut add = |helper, adapter| {
        let index = bodies.len();
        layout.helpers.push(helper);
        layout.retained.push(index);
        layout.bindings.push(Binding::Call(index as u32));
        layout.uses.push(2);
        layout.direct.insert(index);
        bodies.push(adapter);
    };
    for (t, n) in [(Ty::U32, 2), (Ty::U64, 1), (Ty::U128, 1)] {
        add(
            Helper::Typed(Call {
                op: Op::Check,
                args: vec![t.clone()],
                ret: t,
            }),
            body(n),
        );
    }
    for i in 0..19 {
        add(
            Helper::Typed(Call {
                op: Op::Guard(Some(i), None),
                args: vec![Ty::Bool],
                ret: Ty::Void,
            }),
            body(12),
        );
    }
    assert!(layout.inline_frames(&bodies));
    assert_eq!(layout.retained, [0, 2]);
    assert_eq!(layout.bindings[1], Binding::Inline(0));
    assert_eq!(
        layout
            .templates
            .iter()
            .map(|t| t.repeated_cost(2))
            .sum::<usize>(),
        1534
    );

    // A short byte encoding alone must not admit more than 48 copies
    // of instructions, nor may a nested return escape into the caller.
    for mut adapter in [body(12), body(1)] {
        if adapter.ops.len() > 5 {
            adapter.ops.extend([I::I64Eqz, I::I64ExtendI32U]);
        } else {
            adapter.ops.push(I::Return);
        }
        let mut layout = Layout {
            memory_goal: true,
            helpers: vec![check()],
            retained: vec![0],
            bindings: vec![Binding::Call(0)],
            uses: vec![2],
            direct: BTreeSet::from([0]),
            ..Layout::default()
        };
        assert!(!layout.inline_frames(&[adapter]));
    }
}

const SOURCE: &str = r"#![dialect(Rust)]
#![soroban]
#[contract] pub fn forward(a:u32,b:u32)->u32 { a-b }
#[contract] pub fn reverse(a:u32,b:u32)->u32 { b-a }
#[contract] pub fn before(a:i128,b:i128)->bool { a < b }
#[contract] pub fn after(a:i128,b:i128)->bool { b < a }";

#[test]
fn checked_arithmetic_and_ordering_keep_exact_operands_traps_and_replay() {
    use wasmparser::{Operator, Parser, Payload};
    let mut p = crate::soroban::build(SOURCE).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let original = p.methods.clone();
    let engine = Engine::default();
    let mut linker = Linker::<()>::new(&engine);
    let boxed = (2i64 << 32) | 69;
    linker
        .func_wrap("x", "0", move |a: i64, b: i64| {
            assert_eq!((a, b), (boxed, 11));
            -1i64
        })
        .unwrap();
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let (mut bytes, layout) = encode(&p).unwrap();
        let mut matched = 0;
        for (id, helper) in layout.helpers.iter().enumerate() {
            let Helper::Typed(c) = helper else { continue };
            let count = match &c.op {
                Op::Check if c.ret == Ty::U32 => 4,
                Op::Arithmetic(op) if matches!(op.as_str(), "-" | "<") => 2,
                _ => continue,
            };
            matched += 1;
            assert_eq!(layout.uses[id], count);
            match (goal, layout.bindings[id]) {
                (OptimizationGoal::Cpu, Binding::Call(_)) => {}
                (OptimizationGoal::Memory, Binding::Inline(t)) => {
                    assert!(layout.templates[t].framed());
                    assert!(layout.templates[t].repeated_cost(count) <= PER_ADAPTER);
                }
                _ => panic!("unexpected checked adapter placement"),
            }
        }
        assert_eq!(matched, 3);
        lift::decode(&mut p, &bytes).unwrap();
        for (method, before) in p.methods.iter().zip(&original) {
            assert_eq!(method.code, before.code);
        }
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = |name: &str| {
            instance
                .get_typed_func::<(i64, i64), i64>(&store, name)
                .unwrap()
        };
        let [forward, reverse, before, after] = ["forward", "reverse", "before", "after"].map(run);
        let (a, b) = (u32val(12), u32val(3));
        assert_eq!(forward.call(&mut store, (a, b)).unwrap(), u32val(9));
        assert_eq!(reverse.call(&mut store, (b, a)).unwrap(), u32val(9));
        assert!(forward.call(&mut store, (b, a)).is_err());
        assert!(reverse.call(&mut store, (a, b)).is_err());
        assert!(forward.call(&mut store, (a | 256, b)).is_err());
        assert!(reverse.call(&mut store, (b, a | 256)).is_err());
        assert_eq!(before.call(&mut store, (-245, 11)).unwrap(), 1);
        assert_eq!(after.call(&mut store, (-245, 11)).unwrap(), 0);
        assert_eq!(before.call(&mut store, (boxed, 11)).unwrap(), 1);
        assert_eq!(after.call(&mut store, (11, boxed)).unwrap(), 1);

        if goal == OptimizationGoal::Memory {
            let at = Parser::new(0)
                .parse_all(&bytes)
                .find_map(|item| {
                    let Payload::CodeSectionEntry(body) = item.unwrap() else {
                        return None;
                    };
                    body.get_operators_reader()
                        .unwrap()
                        .into_iter_with_offsets()
                        .find_map(|step| {
                            let (op, at) = step.unwrap();
                            matches!(op, Operator::I64LtU).then_some(at)
                        })
                })
                .unwrap();
            bytes[at] = 0x56; // i64.gt_u removes the original underflow check.
            Module::new(&engine, &bytes[..]).unwrap();
            assert!(lift::decode(&mut p, &bytes).is_err());
        }
    }
}
