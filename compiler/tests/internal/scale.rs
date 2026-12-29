use super::*;
use crate::OptimizationGoal;
use ethnum::I256;
use wasmi::{Caller, Engine, Linker, Module, Store};

const SOURCE: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Env,I256};
#[contract] pub struct Scale;
#[contractimpl] impl Scale {
    pub fn optional(e:Env,x:i128,rate:u32)->Option<i128> {
        I256::from_i128(&e,x).mul(&I256::from_i128(&e, rate as i128))
            .div(&I256::from_i32(&e,10000)).to_i128()
    }
    pub fn strict(e:Env,x:i128,rate:u32)->i128 {
        let q=I256::from_i128(&e,x).mul(&I256::from_i128(&e, rate as i128))
            .div(&I256::from_i32(&e,10000));
        q.to_i128().unwrap()
    }
}";

fn source(text: &str) -> Program {
    let mut p = crate::soroban::build(text).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

// The source fixture constructs its divisor with from_i32. To exercise
// the full unsigned range, change only the folded I256 constant.
fn denominator(m: &mut Method) -> &mut Call {
    m.code
        .iter_mut()
        .find_map(|step| match step {
            Step::Call(c)
                if c.ret == Ty::I256 && matches!(&c.op, Op::Literal(n) if n == "10000") =>
            {
                Some(c)
            }
            _ => None,
        })
        .expect("folded divisor")
}

#[test]
fn every_signed_boundary_and_long_division_carry_matches_the_wide_value() {
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        for d in [1, 3, 10000, 65537, i32::MAX as u32, u32::MAX] {
            let mut p = if d == u32::MAX {
                // With x=i128::MAX and rate=d the second division sees
                // 0xffff_fffe_ffff_ffff. Signed rem/div would be wrong.
                let mut p = source(SOURCE);
                for method in &mut p.methods {
                    denominator(method).op = Op::Literal(d.to_string());
                }
                p
            } else {
                source(&SOURCE.replace("10000", &d.to_string()))
            };
            for method in &p.methods {
                assert_eq!(divisor(method), Some(d), "{:?}", method.code);
            }
            p.defs.optimization = goal;
            let (wasm, _) = encode(&p).unwrap();
            lift::decode(&mut p, &wasm).unwrap();
            let engine = Engine::default();
            let module = Module::new(&engine, &wasm[..]).unwrap();
            let mut linker = Linker::<i128>::new(&engine);
            linker
                .func_wrap("i", "7", |c: Caller<'_, i128>, v: i64| {
                    assert_eq!(v, 69);
                    *c.data() as i64
                })
                .unwrap();
            linker
                .func_wrap("i", "8", |c: Caller<'_, i128>, v: i64| {
                    assert_eq!(v, 69);
                    (*c.data() >> 64) as i64
                })
                .unwrap();
            linker
                .func_wrap("i", "6", |mut c: Caller<'_, i128>, hi: i64, lo: i64| {
                    *c.data_mut() = (i128::from(hi) << 64) | i128::from(lo as u64);
                    (2i64 << 32) | 69
                })
                .unwrap();
            let mut store = Store::new(&engine, 0);
            let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
            let methods = ["optional", "strict"]
                .map(|name| vm.get_typed_func::<(i64, i64), i64>(&store, name).unwrap());
            for x in [
                i128::MIN,
                i128::MIN + 1,
                -(1 << 96),
                -((1 << 64) + 1),
                -(1 << 64),
                -(1 << 55) - 1,
                -(1 << 55),
                -17,
                -1,
                0,
                1,
                27,
                1 << 32,
                (1 << 55) - 1,
                1 << 55,
                (1 << 64) - 1,
                (1 << 96) + 23,
                i128::MAX - 1,
                i128::MAX,
            ] {
                for r in [0, 1, 3, 9999, 10000, 10001, d, 1 << 31, u32::MAX] {
                    let value = I256::from(x) * I256::from(r) / I256::from(d);
                    let want = i128::try_from(value).ok();
                    let input = if (-(1i128 << 55)..(1i128 << 55)).contains(&x) {
                        ((x as i64) << 8) | 11
                    } else {
                        69
                    };
                    for (j, method) in methods.iter().enumerate() {
                        *store.data_mut() = x;
                        let out = method.call(&mut store, (input, (i64::from(r) << 32) | 4));
                        if j == 1 && want.is_none() {
                            assert!(out.is_err());
                            continue;
                        }
                        let got = match out.unwrap() {
                            2 => None,
                            v if v & 255 == 11 => Some(i128::from(v >> 8)),
                            v => {
                                assert_eq!(v, (2i64 << 32) | 69);
                                Some(*store.data())
                            }
                        };
                        assert_eq!(got, want, "{x} * {r} / {d}");
                    }
                }
            }
            assert!(methods[0].call(&mut store, (11, 5)).is_err());
            assert!(methods[1].call(&mut store, (2, 4)).is_err());
        }
    }
}

#[test]
fn only_a_complete_scale_with_a_constant_u32_divisor_can_hide_the_wide_result() {
    let p = source(SOURCE);
    let optional = p.methods.iter().find(|m| m.name == "optional").unwrap();
    assert_eq!(divisor(optional), Some(10000));

    // An unsigned amount can exceed the signed i128 bound.
    let mut unsigned = optional.clone();
    let first = unsigned
        .code
        .iter_mut()
        .find_map(|step| match step {
            Step::Call(c) if operation(c) => Some(c),
            _ => None,
        })
        .unwrap();
    assert_eq!(first.args, [Ty::I128]);
    first.args[0] = Ty::U128;
    assert!(divisor(&unsigned).is_none());

    // Multiplication followed directly by narrowing has no divisor.
    let product = source(&SOURCE.replace(".div(&I256::from_i32(&e,10000))", ""));
    for method in &product.methods {
        assert!(divisor(method).is_none());
    }

    for op in [
        Op::Literal((1u64 << 32).to_string()),
        Op::Storage("denominator".into(), "get".into()),
    ] {
        let mut dynamic = optional.clone();
        denominator(&mut dynamic).op = op;
        assert!(divisor(&dynamic).is_none());
    }

    // Exposing the quotient as a Val must preserve its I256 representation.
    let expose = Step::Call(Call {
        op: Op::Representation,
        args: vec![Ty::I256],
        ret: Ty::Val,
    });
    assert!(consumer(optional, &[expose]).is_none());
}

#[test]
fn royalty_fields_replay_the_original_product_and_bind_the_divisor() {
    use wasmparser::{Operator, Parser, Payload};
    let mut p = source(include_str!("../../../examples/collectible/collectible.rt"));
    let royalty = p
        .methods
        .iter()
        .position(|m| m.name == "royalty_info")
        .unwrap();
    assert_eq!(
        divisor(&p.methods[royalty]),
        Some(10000),
        "{:?}",
        p.methods[royalty].code
    );
    let original = p.methods.clone();
    for goal in [OptimizationGoal::Memory, OptimizationGoal::Cpu] {
        p.defs.optimization = goal;
        let (mut wasm, _) = encode(&p).unwrap();
        let module = Module::new(&Engine::default(), &wasm[..]).unwrap();
        assert!(!module
            .imports()
            .any(|i| i.module() == "i" && matches!(i.name(), "x" | "y")));
        lift::decode(&mut p, &wasm).unwrap();
        for (m, old) in p.methods.iter().zip(&original) {
            assert_eq!(m.code, old.code);
        }
        let mut sites = vec![];
        for row in Parser::new(0).parse_all(&wasm) {
            if let Payload::CodeSectionEntry(body) = row.unwrap() {
                let mut constant = None;
                for op in body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                {
                    let (op, at) = op.unwrap();
                    if matches!(op, Operator::I64DivU | Operator::I64RemU) {
                        sites.extend(constant);
                    }
                    constant = matches!(op, Operator::I64Const { value: 10000 }).then_some(at + 1);
                }
            }
        }
        assert_eq!(sites.len(), 8);
        wasm[sites[0]] ^= 1;
        wasmparser::Validator::new().validate_all(&wasm).unwrap();
        let mut changed = source(include_str!("../../../examples/collectible/collectible.rt"));
        changed.defs.optimization = goal;
        assert!(lift::decode(&mut changed, &wasm).is_err());
    }
}

#[test]
fn alternate_uses_signed_rates_and_observers_retain_the_general_calculation() {
    let mut p = source(SOURCE);
    let mut spaces = vec![Space::default(), Space::default()];
    spaces[0].observes_handles = true;
    Space::plan_scales(&p, &mut spaces);
    assert!(spaces[0].scale.is_none() && spaces[1].scale.is_some());
    for alternative in [
        SOURCE.replace("10000", "0"),
        SOURCE.replace("10000", "-1"),
        SOURCE.replace("rate:u32", "rate:i32"),
        SOURCE.replace(".div(", ".add("),
        SOURCE.replace("q.to_i128()", "q.add(&q).to_i128()"),
        SOURCE.replace("q.to_i128()", "{let a=q.to_i128();let _x=a;q.to_i128()}"),
    ] {
        let alt = source(&alternative);
        let m = alt.methods.iter().find(|m| m.name == "strict").unwrap();
        assert!(divisor(m).is_none());
    }
    let strict = p.methods.iter_mut().find(|m| m.name == "strict").unwrap();
    let slot = strict
        .code
        .iter()
        .rev()
        .find_map(|s| match s {
            Step::Get(v) if strict.locals[*v as usize] == Ty::I256 => Some(*v),
            _ => None,
        })
        .unwrap();
    strict.locals[slot as usize] = Ty::I128;
    assert!(divisor(strict).is_none());
    strict.locals[slot as usize] = Ty::I256;
    strict.code.insert(
        0,
        Step::Block(vec![Step::If(vec![], vec![Step::Get(slot)])]),
    );
    assert!(divisor(strict).is_none());
}

#[test]
fn different_denominators_do_not_redirect_unrelated_wide_consumers() {
    let text = SOURCE.replacen("10000", "2", 1).replace(
        "impl Scale {",
        "impl Scale {
        pub fn wide(x:I256,y:I256)->I256{x.mul(&y).div(&y)}
    ",
    );
    let mut p = source(&text);
    let original = p.methods.clone();
    for mode in [OptimizationGoal::Memory, OptimizationGoal::Cpu] {
        p.defs.optimization = mode;
        let (wasm, layout) = encode(&p).unwrap();
        let denominators = layout
            .helpers
            .iter()
            .filter_map(|h| match h {
                Helper::Scale(_, d) => Some(*d),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(denominators, BTreeSet::from([2, 10000]));
        lift::decode(&mut p, &wasm).unwrap();
        for (m, old) in p.methods.iter().zip(&original) {
            assert_eq!(m.code, old.code);
        }
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::<()>::new(&engine);
        for i in module.imports() {
            linker
                .func_new(
                    i.module(),
                    i.name(),
                    i.ty().func().unwrap().clone(),
                    |_, _, _| panic!("immediate path"),
                )
                .unwrap();
        }
        for field in ["x", "y"] {
            assert!(module
                .imports()
                .any(|i| (i.module(), i.name()) == ("i", field)));
        }
        let mut store = Store::new(&engine, ());
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let n = |x: i64| (x << 8) | 11;
        for (name, val) in [("optional", 15000), ("strict", 3)] {
            let f = vm.get_typed_func::<(i64, i64), i64>(&store, name).unwrap();
            assert_eq!(
                f.call(&mut store, (n(10000), (3 << 32) | 4)).unwrap(),
                n(val)
            );
        }
        let f = vm
            .get_typed_func::<(i64, i64), i64>(&store, "wide")
            .unwrap();
        assert_eq!(
            f.call(&mut store, ((91 << 8) | 13, (7 << 8) | 13)).unwrap(),
            (91 << 8) | 13
        );
    }
}
