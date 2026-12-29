use super::*;
use crate::OptimizationGoal;
use adapters::u32val;
use wasmi::{Caller, Engine, Linker, Module, Store};
use I::{I64Const as K, LocalGet as G};

fn guard(code: Option<u32>) -> Helper {
    Helper::Typed(Call {
        op: Op::Guard(code, None),
        args: vec![Ty::Bool],
        ret: Ty::Void,
    })
}

#[test]
fn only_few_use_static_guards_and_storage_wrappers_can_spend_the_budget() {
    let check = guard(Some(7));
    assert!(repeatable(&check, 2));
    assert!(repeatable(&check, 6));
    for n in [0, 1, 7, usize::MAX] {
        assert!(!repeatable(&check, n));
    }
    assert!(!repeatable(&guard(None), 2));
    assert!(!repeatable(&Helper::Page, 2));
    let write = Call {
        op: Op::Storage("Balance".into(), "set".into()),
        args: vec![Ty::Address, Ty::I128],
        ret: Ty::Void,
    };
    assert!(repeatable(&Helper::Keyed(write.clone()), 2));
    assert!(repeatable(&Helper::Typed(write.clone()), 2));
    assert!(!repeatable(&Helper::Buffer(write), 2));

    let copy = Adapter {
        ops: vec![K(1), G(0), K(2), I::Call(0)],
        ..Adapter::default()
    }
    .frame(1, 1)
    .unwrap();
    assert!(copy.framed());
    // Two local indices, a local group and a wider body length.
    let budget = 2 * (copy.bytes.len() + 8 + 6 + 4);
    let mut remaining = budget - 1;
    assert!(!copy.reserve_repeated(2, &mut remaining));
    assert_eq!(remaining, budget - 1);
    remaining = budget;
    assert!(copy.reserve_repeated(2, &mut remaining));
    assert_eq!(remaining, 0);
    let large = Template {
        bytes: vec![0; PER_ADAPTER / 2],
        ops: vec![],
    };
    remaining = REPEATED_BUDGET;
    assert!(!large.reserve_repeated(2, &mut remaining));
    assert_eq!(remaining, REPEATED_BUDGET);
}

fn guard_body(code: u32) -> Adapter {
    Adapter {
        ops: vec![
            G(0),
            I::I64Eqz,
            I::If(Block::Empty),
            K((i64::from(code) << 32) | 3),
            I::Call(0),
            I::Unreachable,
            I::End,
            K(2),
        ],
        ..Adapter::default()
    }
}

#[test]
fn charge_all_aliases_and_preserve_indirect_call_targets() {
    let bodies = [guard_body(0), guard_body(0)];
    for (second, direct, inline) in [(3, true, true), (4, true, false), (1, false, false)] {
        let mut layout = Layout {
            imports: 1,
            memory_goal: true,
            retained: vec![0],
            bindings: vec![Binding::Call(1); 2],
            ..Layout::default()
        };
        for _ in 0..3 {
            layout.intern(guard(Some(0)));
        }
        let alias = Helper::Typed(Call {
            op: Op::Guard(Some(0), Some("Other".into())),
            args: vec![Ty::Bool],
            ret: Ty::Void,
        });
        for _ in 0..second {
            layout.intern(alias.clone());
        }
        layout.direct.insert(0);
        if direct {
            layout.direct.insert(1);
        }
        assert_eq!(layout.inline_frames(&bodies), inline);
        assert_eq!(layout.bindings[0], layout.bindings[1]);
        assert_eq!(layout.retained.is_empty(), inline);
    }
}

#[test]
fn spend_the_module_budget_once_in_retained_order() {
    let mut layout = Layout {
        imports: 1,
        memory_goal: true,
        ..Layout::default()
    };
    let mut bodies = vec![];
    for code in 8..72 {
        let id = layout.intern(guard(Some(code)));
        layout.intern(guard(Some(code)));
        layout.direct.insert(id as usize);
        layout.retained.push(id as usize);
        layout.bindings.push(Binding::Call(1 + id));
        bodies.push(guard_body(code));
    }
    assert!(layout.inline_frames(&bodies));
    // All 64 codes have the same encoded length. The next equal-sized
    // adapter must stay in the module, at the first non-imported index.
    let cost = 2 * (layout.templates[0].bytes.len() + 4);
    let n = REPEATED_BUDGET / cost;
    assert_eq!(layout.templates.len(), n);
    assert_eq!(layout.retained, (n..64).collect::<Vec<_>>());
    assert_eq!(layout.bindings[n - 1], Binding::Inline(n - 1));
    assert_eq!(layout.bindings[n], Binding::Call(1));
}

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracterror,assert_with_error,Env,Error,Symbol,symbol_short};
const COUNT: Symbol = symbol_short!("Count");
#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum Fault { Denied = 7 }
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn run(e:Env,n:u32,after:u32)->u32 {
        assert_with_error!(&e,n!=0,Fault::Denied);
        e.storage().instance().set(&COUNT,&n);
        assert_with_error!(&e,n!=1,Fault::Denied);
        e.storage().instance().set(&COUNT,&after);
        after
    }
    pub fn dynamic(e:Env,n:u32) {
        assert_with_error!(&e,n>0,Error::from_contract_error(n));
    }
}"#;

#[test]
fn repeated_guards_and_writes_replay_in_order_and_preserve_the_failure_trap() {
    let mut p = crate::soroban::build(SOURCE).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let original = p.methods.clone();
    let engine = Engine::default();
    let key = soroban_env_common::Symbol::try_from_small_str("Count")
        .unwrap()
        .to_val()
        .get_payload() as i64;
    let error = (7i64 << 32) | 3;
    let mut linker = Linker::<Vec<i64>>::new(&engine);
    linker
        .func_wrap(
            "l",
            "_",
            move |mut c: Caller<'_, Vec<i64>>, k: i64, v: i64, domain: i64| {
                assert_eq!((k, domain), (key, 2));
                c.data_mut().push(v);
                2i64
            },
        )
        .unwrap();
    linker
        .func_wrap("x", "5", |mut c: Caller<'_, Vec<i64>>, e: i64| {
            c.data_mut().push(e);
            // Even an unexpectedly returning host must stop execution.
            2i64
        })
        .unwrap();
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let (bytes, layout) = encode(&p).unwrap();
        let mut matched = 0;
        for (i, h) in layout.helpers.iter().enumerate() {
            let Helper::Typed(Call { op, .. }) = h else {
                continue;
            };
            if !matches!(op, Op::Guard(Some(7), _) | Op::Storage(..)) {
                continue;
            }
            matched += 1;
            assert_eq!(layout.uses[i], 2);
            if goal == OptimizationGoal::Cpu {
                assert!(matches!(layout.bindings[i], Binding::Call(_)));
                continue;
            }
            let Binding::Inline(id) = layout.bindings[i] else {
                panic!("expected memory profile to inline both repeated adapters");
            };
            let template = &layout.templates[id];
            assert_eq!(template.framed(), matches!(op, Op::Storage(..)));
            if matches!(op, Op::Guard(..)) {
                let mut changed = bytes.clone();
                let at = changed
                    .windows(template.bytes.len())
                    .position(|w| w == template.bytes.as_slice())
                    .unwrap();
                assert_eq!(changed[at], 0x50);
                changed[at] = 0xa7; // Replace i64.eqz with i32.wrap_i64.
                Module::new(&engine, &changed[..]).unwrap();
                assert!(lift::decode(&mut p, &changed).is_err());
            }
        }
        assert_eq!(matched, 2);
        lift::decode(&mut p, &bytes).unwrap();
        for (method, before) in p.methods.iter().zip(&original) {
            assert_eq!(method.code, before.code);
        }
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut store = Store::new(&engine, Vec::new());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = instance
            .get_typed_func::<(i64, i64), i64>(&store, "run")
            .unwrap();
        // A raw non-u32 must still fail before any guard or write.
        assert!(run.call(&mut store, (3, u32val(8))).is_err());
        assert!(store.data().is_empty());
        for (n, expected, writes) in [
            (0, None, vec![error]),
            (1, None, vec![u32val(1), error]),
            (2, Some(u32val(8)), vec![u32val(2), u32val(8)]),
        ] {
            store.data_mut().clear();
            assert_eq!(run.call(&mut store, (u32val(n), u32val(8))).ok(), expected);
            assert_eq!(*store.data(), writes);
        }
    }
}
