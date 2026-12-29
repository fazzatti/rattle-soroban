use super::*;
use crate::OptimizationGoal;
use wasmi::{Engine, Linker, Module, Store, Val};

#[test]
fn only_an_adjacent_typed_rhs_and_strict_comparison_or_equality_can_fold() {
    let mut space = linear::Space::default();
    let code = vec![
        Step::Call(Call {
            op: Op::Literal(i128::MAX.to_string()),
            args: vec![],
            ret: Ty::I128,
        }),
        Step::Call(Call {
            op: Op::Arithmetic("<".into()),
            args: vec![Ty::I128; 2],
            ret: Ty::Bool,
        }),
    ];
    let test = ceiling(&code, &space).unwrap();
    let mut restored = vec![];
    for (address, predicate) in [(true, false), (false, true)] {
        assert!(test.restore(&mut restored, address, predicate).is_err());
    }
    let compare = test.restore(&mut restored, false, false).unwrap().clone();
    restored.push(Step::Call(compare));
    assert_eq!(restored, code);
    assert!(ceiling(&code[..1], &space).is_none());
    let mut interrupted = code.clone();
    interrupted.insert(1, Step::Get(1));
    assert!(ceiling(&interrupted, &space).is_none());
    for index in [0, 1] {
        let mutate = |edit: fn(&mut Call)| {
            let mut other = code.clone();
            let Step::Call(c) = &mut other[index] else {
                unreachable!()
            };
            edit(c);
            assert!(ceiling(&other, &space).is_none());
        };
        mutate(|c| c.ret = Ty::U128);
        mutate(|c| c.args = vec![Ty::I128]);
        mutate(|c| c.args = vec![Ty::U128, Ty::I128]);
        mutate(|c| c.op = Op::Literal((i128::MAX - 1).to_string()));
        mutate(|c| c.op = Op::Arithmetic("<=".into()));
    }

    // An ordinary comparison can already be interned when the loop guard
    // is emitted. Its predicate adapter must never split the folded pair.
    let mut layout = Layout::default();
    let plain = vec![Step::Get(1), Step::Get(2), code[1].clone()];
    let mut guard = vec![Step::Get(1)];
    guard.extend(code.clone());
    layout.collect(&plain, &space);
    layout.collect(&guard, &space);
    assert!(layout.guard_comparison(&plain, &space).is_some());
    assert!(layout.guard_comparison(&guard, &space).is_none());
    space.observes_handles = true;
    assert!(ceiling(&code, &space).is_none());
}

#[test]
fn callers_that_inspect_host_handles_keep_the_original_allocations() {
    let p = crate::soroban::build(
        r"#![no_std]
        use soroban_sdk::{contract,contractimpl,Bytes,Env};
        fn fits(a:i128)->bool { a < i128::MAX }
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn observed(e:Env,a:i128)->(bool,u64) {
                let before=Bytes::new(&e).to_val().get_payload();
                let ok=fits(a);
                (ok,Bytes::new(&e).to_val().get_payload()-before)
            }
        }",
    )
    .unwrap();
    let (_, layout) = encode(&p).unwrap();
    assert!(!layout
        .helpers
        .iter()
        .any(|h| matches!(h, Helper::Ceiling(_))));
}

fn small(n: i64) -> i64 {
    (n << 8) | 11
}

const MAX: i64 = 69;
const EQUAL: i64 = (2 << 32) | 69;
const LESS: i64 = (4 << 32) | 69;
const INVALID: i64 = (6 << 32) | 69;

#[derive(Default)]
struct Trace {
    fail: bool,
    builds: usize,
    compares: Vec<i64>,
    balances: usize,
}

fn link(engine: &Engine, module: &Module) -> Linker<Trace> {
    let mut linker = Linker::<Trace>::new(engine);
    for import in module.imports() {
        let name = host::IMPORTS
            .iter()
            .find(|h| (h.1, h.2) == (import.module(), import.name()))
            .unwrap()
            .0;
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut c, args, out| {
                    let raw = |i: usize| args[i].i64().unwrap();
                    let symbol = |s: &str| {
                        soroban_env_common::Symbol::try_from_small_str(s)
                            .unwrap()
                            .to_val()
                            .get_payload() as i64
                    };
                    let trace = c.data_mut();
                    let result = match name {
                        "obj_from_i128_pieces" => {
                            assert_eq!((raw(0), raw(1)), (i64::MAX, -1));
                            trace.builds += 1;
                            if std::mem::take(&mut trace.fail) {
                                return Err(wasmi::Error::new("constructor failed"));
                            }
                            MAX
                        }
                        "obj_cmp" => {
                            assert_eq!(raw(1), MAX);
                            trace.compares.push(raw(0));
                            match raw(0) {
                                MAX | EQUAL => 0,
                                LESS => -1,
                                INVALID => return Err(wasmi::Error::new("invalid object")),
                                _ => panic!("unexpected comparison"),
                            }
                        }
                        "has_contract_data" => 1,
                        "get_contract_data" => match raw(0) {
                            k if k == symbol("Supply") => small(100_000),
                            k if k == symbol("Virtual") => small(100),
                            k if k == symbol("Asset") => 77,
                            _ => panic!("unexpected storage key"),
                        },
                        "get_current_contract_address" => (2i64 << 32) | 77,
                        "vec_new" | "vec_push_back" | "vec_new_from_linear_memory" => 75,
                        "call" => {
                            assert_eq!(raw(1), symbol("balance"));
                            trace.balances += 1;
                            small(1_000)
                        }
                        _ => panic!("unexpected call {name}"),
                    };
                    out[0] = Val::I64(result);
                    Ok(())
                },
            )
            .unwrap();
    }
    linker
}

fn compile(source: &str, goal: OptimizationGoal) -> (Program, Vec<u8>) {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p.defs.optimization = goal;
    let (bytes, layout) = encode(&p).unwrap();
    assert_eq!(
        layout
            .helpers
            .iter()
            .filter(|h| matches!(h, Helper::Ceiling(_)))
            .count(),
        2
    );
    lift::decode(&mut p, &bytes).unwrap();
    (p, bytes)
}

#[test]
fn immediate_boundaries_skip_both_host_calls_and_objects_keep_their_checks() {
    use wasmparser::{Operator, Parser, Payload};
    let source = r"#![no_std]
        use soroban_sdk::{contract,contractimpl};
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn less(x:i128)->bool { x < i128::MAX }
            pub fn equal(x:i128)->bool { x == i128::MAX }
        }";
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let (mut p, mut bytes) = compile(source, goal);
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let linker = link(&engine, &module);
        let mut store = Store::new(
            &engine,
            Trace {
                fail: true,
                ..Trace::default()
            },
        );
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let less = instance.get_typed_func::<i64, i64>(&store, "less").unwrap();
        let equal = instance
            .get_typed_func::<i64, i64>(&store, "equal")
            .unwrap();
        for x in [-(1i64 << 55), -1, 0, 1, (1i64 << 55) - 1] {
            assert_eq!(less.call(&mut store, small(x)).unwrap(), 1);
            assert_eq!(equal.call(&mut store, small(x)).unwrap(), 0);
        }
        for bad in [4, 10, 69 | 256] {
            assert!(less.call(&mut store, bad).is_err());
            assert!(equal.call(&mut store, bad).is_err());
        }
        assert_eq!(store.data().builds, 0);
        assert!(store.data().compares.is_empty());
        let err = less.call(&mut store, EQUAL).unwrap_err();
        assert!(err.to_string().contains("constructor failed"));
        assert_eq!(less.call(&mut store, EQUAL).unwrap(), 0);
        assert_eq!(equal.call(&mut store, EQUAL).unwrap(), 1);
        assert_eq!(less.call(&mut store, LESS).unwrap(), 1);
        assert_eq!(equal.call(&mut store, LESS).unwrap(), 0);
        let err = equal.call(&mut store, INVALID).unwrap_err();
        assert!(err.to_string().contains("invalid object"));
        assert_eq!(store.data().compares, [EQUAL, EQUAL, LESS, LESS, INVALID]);

        // Keep the Wasm well-typed but invert the immediate tag test.
        let mut guard = None;
        for item in Parser::new(0).parse_all(&bytes) {
            let Payload::CodeSectionEntry(body) = item.unwrap() else {
                continue;
            };
            let mut previous = false;
            for step in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (op, at) = step.unwrap();
                if previous && matches!(op, Operator::I64Eq) {
                    guard = Some(at);
                }
                previous = matches!(op, Operator::I64Const { value: 11 });
            }
        }
        bytes[guard.unwrap()] = 0x52; // i64.ne
        Module::new(&engine, &bytes[..]).unwrap();
        assert!(lift::decode(&mut p, &bytes).is_err());
    }
}

#[test]
fn real_vault_previews_keep_rounding_and_balance_calls_without_boxing_the_bound() {
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let (_, bytes) = compile(include_str!("../../../examples/vault/vault.rt"), goal);
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let linker = link(&engine, &module);
        let mut store = Store::new(&engine, Trace::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        for (method, arg, answer) in [
            ("preview_deposit", 75, 7500),
            ("preview_mint", 7509, 76),
            ("preview_withdraw", 94, 9400),
            ("preview_redeem", 7509, 75),
        ] {
            let f = instance.get_typed_func::<i64, i64>(&store, method).unwrap();
            assert_eq!(f.call(&mut store, small(arg)).unwrap(), small(answer));
        }
        assert_eq!(store.data().balances, 4);
        assert_eq!(store.data().builds, 0);
        assert!(store.data().compares.is_empty());
    }
}
