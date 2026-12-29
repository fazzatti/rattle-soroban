use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Linker, Module, Store};

const CONTRACT: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,I256};
#[contract] pub struct Math;
#[contractimpl] impl Math {
    pub fn quotient(a:I256,b:I256)->Option<I256>{ a.checked_div(&b) }
    pub fn remainder(a:I256,b:I256)->Option<I256>{ a.checked_rem_euclid(&b) }
    pub fn product(a:I256,b:I256)->I256{ a.mul(&b) }
    pub fn raw(a:I256,b:I256)->I256{ host::i256_mul(a,b) }
}";

#[test]
fn checked_division_carries_zero_and_boxed_results_and_raw_calls_stay_raw() {
    let small = |x: i64| (x << 8) | 13;
    const BIG: i64 = (1i64 << 32) | 71;
    type Trace = Vec<(&'static str, i64, i64)>;
    for profile in [OptimizationGoal::Memory, OptimizationGoal::Cpu] {
        let mut p = crate::soroban::build(CONTRACT).unwrap();
        p.defs.optimization = profile;
        let (wasm, _) = encode(&p).unwrap();
        lift::decode(&mut p, &wasm).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        for (name, op) in [("x", "mul"), ("y", "div"), ("z", "rem")] {
            linker
                .func_wrap(
                    "i",
                    name,
                    move |mut c: Caller<'_, Trace>, x: i64, y: i64| {
                        c.data_mut().push((op, x, y));
                        BIG
                    },
                )
                .unwrap();
        }
        for &name in integers::accessors(&Ty::I256).unwrap().1 {
            let (_, ns, f, ..) = *host::get(name).unwrap();
            linker
                .func_wrap(ns, f, move |h: i64| {
                    assert_eq!(h, BIG);
                    if name.ends_with("lo_lo") {
                        1_i64 << 55
                    } else {
                        0
                    }
                })
                .unwrap();
        }
        let mut store = Store::new(&engine, Trace::new());
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let op = |name: &str| vm.get_typed_func::<(i64, i64), i64>(&store, name).unwrap();
        let (div, rem, prod, raw) = (op("quotient"), op("remainder"), op("product"), op("raw"));
        for (x, y) in [
            (-7_i64, 3_i64),
            (-7, -3),
            (7, -3),
            (7, 3),
            (-(1 << 55), -(1 << 55)),
            (0, -1),
        ] {
            assert_eq!(
                div.call(&mut store, (small(x), small(y))).unwrap(),
                small(x / y)
            );
            assert_eq!(
                rem.call(&mut store, (small(x), small(y))).unwrap(),
                small(x.rem_euclid(y))
            );
        }
        for f in [&div, &rem] {
            assert_eq!(f.call(&mut store, (small(8), small(0))).unwrap(), 2);
        }
        assert_eq!(
            prod.call(&mut store, (small(-8), small(9))).unwrap(),
            small(-72)
        );
        assert!(store.data().is_empty());
        for (f, op, x, y) in [
            (&div, "div", small(-(1 << 55)), small(-1)),
            (&rem, "rem", BIG, small(3)),
            (&prod, "mul", small(1 << 32), small(1 << 32)),
            (&raw, "mul", small(3), small(7)),
        ] {
            assert_eq!(f.call(&mut store, (x, y)).unwrap(), BIG);
            assert_eq!(store.data_mut().pop(), Some((op, x, y)));
            assert!(store.data().is_empty());
        }
    }
}
