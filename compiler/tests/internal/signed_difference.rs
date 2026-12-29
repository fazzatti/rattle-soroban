use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Linker, Module, Store};

fn program(extra: &str, mode: OptimizationGoal) -> Program {
    let mut p = crate::soroban::build(&format!(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl,Env,I256}};
        #[contract] pub struct Price;
        #[contractimpl] impl Price {{
            pub fn add(x:I256,y:I256)->I256{{x.add(&y)}}
            {extra}
        }}"
    ))
    .unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p.defs.optimization = mode;
    p
}

fn math(extra: &str, mode: OptimizationGoal) -> Vec<u8> {
    let mut p = program(extra, mode);
    let prior = p.methods.clone();
    let (wasm, _) = encode(&p).unwrap();
    lift::decode(&mut p, &wasm).unwrap();
    for (a, b) in p.methods.iter().zip(prior) {
        assert_eq!(a.code, b.code);
    }
    wasm
}

fn subtraction(wasm: &[u8]) -> bool {
    let module = Module::new(&Engine::default(), wasm).unwrap();
    module
        .imports()
        .any(|i| (i.module(), i.name()) == ("i", "w"))
}

#[test]
fn fixed_and_narrow_subtrahends_keep_fallback_values_and_errors() {
    for mode in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let wasm = math(
            r"
            pub fn adjust(env:Env,x:I256,up:bool)->I256{
                let one=I256::from_i32(&env,1);
                if up { x.add(&one) } else { x.sub(&one) }
            }
            pub fn remove(env:Env,x:I256,b:i32)->I256{
                x.sub(&I256::from_i32(&env,b))
            }",
            mode,
        );
        assert!(!subtraction(&wasm));
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        const OBJECT: i64 = (1 << 32) | 71;
        let small = |v: i64| (v << 8) | 13;
        linker
            .func_wrap(
                "i",
                "v",
                |mut c: Caller<'_, Vec<(i64, i64)>>, a: i64, b: i64| -> Result<i64, wasmi::Error> {
                    c.data_mut().push((a, b));
                    if a == OBJECT {
                        Err(wasmi::Error::new("ArithDomain"))
                    } else {
                        Ok(OBJECT)
                    }
                },
            )
            .unwrap();
        let mut store = Store::new(&engine, Vec::new());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let adjust = instance
            .get_typed_func::<(i64, i64), i64>(&store, "adjust")
            .unwrap();
        let remove = instance
            .get_typed_func::<(i64, i64), i64>(&store, "remove")
            .unwrap();
        assert_eq!(adjust.call(&mut store, (small(7), 0)).unwrap(), small(6));
        assert_eq!(adjust.call(&mut store, (small(7), 1)).unwrap(), small(8));
        assert!(store.data().is_empty());
        let min = small(-(1 << 55));
        assert_eq!(adjust.call(&mut store, (min, 0)).unwrap(), OBJECT);
        assert_eq!(store.data_mut().pop(), Some((min, small(-1))));
        for v in [i32::MIN, -1, 0, 17, i32::MAX] {
            let arg = ((v as i64) << 32) | 5;
            assert!(remove
                .call(&mut store, (OBJECT, arg))
                .unwrap_err()
                .to_string()
                .contains("ArithDomain"));
            assert_eq!(store.data_mut().pop(), Some((OBJECT, small(-i64::from(v)))));
        }
        let mut p =
            crate::soroban::build(include_str!("../../../examples/vault/vault.rt")).unwrap();
        p.defs.optimization = mode;
        frontend::constants::simplify(&mut p);
        let (bytes, _) = encode(&p).unwrap();
        assert!(!subtraction(&bytes));
        lift::decode(&mut p, &bytes).unwrap();
    }
}

#[test]
fn unproven_operands_and_explicit_calls_keep_the_original_import() {
    for extra in [
        "pub fn sub(x:I256,y:I256)->I256{x.sub(&y)}",
        "pub fn sub(x:I256,y:I256)->I256{host::i256_sub(x,y)}",
        "pub fn raw(x:I256,y:I256)->I256{host::i256_sub(x,y)}
         pub fn sub(e:Env,x:I256)->I256{x.sub(&I256::from_i32(&e,1))}",
        "pub fn neg(e:Env,x:I256)->I256{x.sub(&I256::from_i128(&e,-36028797018963968i128))}",
    ] {
        assert!(
            subtraction(&math(extra, OptimizationGoal::Memory)),
            "{extra}"
        );
    }
}

#[test]
fn only_the_proven_operand_may_be_negated_in_the_adapter_tail() {
    let p = program(
        "pub fn remove(e:Env,x:I256,b:i32)->I256{x.sub(&I256::from_i32(&e,b))}",
        OptimizationGoal::Cpu,
    );
    let mut layout = Layout::default();
    layout.intern(Helper::Typed(Call {
        op: Op::Arithmetic("-".into()),
        args: vec![Ty::I256; 2],
        ret: Ty::I256,
    }));
    let mut pool = Pool {
        hosts: vec!["i256_add", "i256_sub"],
        ..Pool::default()
    };
    // The second source operand is narrow. A reversed adapter would
    // negate the arbitrary first operand, which may be a boxed object.
    let mut bodies = [Adapter {
        ops: vec![G(1), G(0), I::Call(1)],
        ..Adapter::default()
    }];
    pool.merge_signed_difference(&p, &layout, &mut bodies);
    assert_eq!(pool.hosts, ["i256_add", "i256_sub"]);
    assert!(matches!(&bodies[0].ops[..], [G(1), G(0), I::Call(1)]));

    bodies[0].ops.swap(0, 1);
    pool.merge_signed_difference(&p, &layout, &mut bodies);
    assert_eq!(pool.hosts, ["i256_add"]);
    assert!(matches!(
        &bodies[0].ops[..],
        [G(0), K(26), G(1), I::I64Sub, I::Call(0)]
    ));
}

#[test]
fn zero_initialized_slots_and_reassigned_loop_captures_are_not_constants() {
    let sub = Call {
        op: Op::Arithmetic("-".into()),
        args: vec![Ty::I256; 2],
        ret: Ty::I256,
    };
    let site = vec![Step::Get(0), Step::Get(1), Step::Call(sub.clone())];
    let one = Step::Call(Call {
        op: Op::Literal("1".into()),
        args: vec![],
        ret: Ty::I256,
    });
    let mut outer = vec![one, Step::Set(1), Step::Block(site.clone())];
    assert!(analyze(&outer, &sub, &mut BTreeSet::new(), false));
    let write = vec![Step::Get(0), Step::Set(1)];
    for changed in [
        Step::If(write.clone(), vec![]),
        Step::Block(write.clone()),
        Step::While(site.clone(), write.clone()),
        Step::Bounded(site.clone(), write.clone(), 2),
    ] {
        for branch in [changed.clone(), Step::Block(vec![changed])] {
            let mut code = outer.clone();
            code.push(branch);
            code.extend(site.clone());
            assert!(!analyze(&code, &sub, &mut BTreeSet::new(), false));
        }
    }
    outer.extend(write);
    outer.extend(site);
    assert!(!analyze(&outer, &sub, &mut BTreeSet::new(), false));
    for n in [-(1i64 << 55), 1 << 55, i64::MIN, i64::MAX] {
        let last = Step::Call(Call {
            op: Op::Literal(n.to_string()),
            args: vec![],
            ret: Ty::I256,
        });
        assert!(!small(Some(&last), &BTreeSet::new()));
    }
}
