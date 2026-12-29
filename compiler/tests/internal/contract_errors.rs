use super::*;
use wasmi::{Caller, Engine, Linker, Module, Store};

const CHAIN: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracterror,assert_with_error,panic_with_error,Env};
#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum Fault { Leaf = 7, Middle = 8, Outer = 9 }

fn leaf(e:&Env,x:u32)->u32 {
    assert_with_error!(e,x!=0,Fault::Leaf);
    e.storage().persistent().set(&1u32,&x);
    x+1
}

fn middle(e:&Env,x:u32)->u32 {
    let n=if x!=4 {leaf(e,x)} else {8u32};
    assert_with_error!(e,n!=2,Fault::Middle);
    e.storage().persistent().set(&2u32,&n);
    n
}

#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn run(e:Env,x:u32)->u32 {
        e.storage().persistent().set(&0u32,&x);
        let n=10u32+middle(&e,x);
        assert_with_error!(&e,n!=13,Fault::Outer);
        e.storage().persistent().set(&3u32,&n);
        n
    }
    pub fn fallback(e:Env,x:Option<u32>)->u32 {
        x.unwrap_or_else(|| panic_with_error!(&e,Fault::Leaf))
    }
}";

fn program(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn fail_import(wasm: &[u8]) -> bool {
    let module = Module::new(&Engine::default(), wasm).unwrap();
    module
        .imports()
        .any(|i| (i.module(), i.name()) == ("x", "5"))
}

fn number(n: u32) -> i64 {
    (i64::from(n) << 32) | 4
}

#[test]
fn literal_rejections_escape_private_arms_with_the_original_code_before_any_later_effect() {
    let mut p = program(CHAIN);
    let original = p.methods.clone();
    let (bytes, layout) = encode(&p).unwrap();
    assert!(!fail_import(&bytes));
    assert!(layout
        .sites
        .iter()
        .flatten()
        .any(|s| matches!(s.action,Action::Propagate{depth,..} if depth>0)));
    lift::decode(&mut p, &bytes).unwrap();
    for (method, before) in p.methods.iter().zip(original) {
        assert_eq!(method.code, before.code, "{}", method.name);
    }

    // Record attempted writes. A real host rolls these back after the
    // encoded error leaves the frame. Wasmi sees the raw return word.
    let engine = Engine::default();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    type Writes = Vec<(i64, i64)>;
    let mut linker = Linker::<Writes>::new(&engine);
    linker
        .func_wrap(
            "l",
            "_",
            |mut c: Caller<'_, Writes>, key: i64, v: i64, domain: i64| {
                assert_eq!(domain, 1);
                c.data_mut().push((key, v));
                2i64
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Writes::new());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
    let fallback = instance
        .get_typed_func::<i64, i64>(&store, "fallback")
        .unwrap();
    assert_eq!(fallback.call(&mut store, 2).unwrap(), (7i64 << 32) | 3);
    assert_eq!(fallback.call(&mut store, number(0)).unwrap(), number(0));
    assert!(run.call(&mut store, 3).is_err());
    assert!(store.data().is_empty());
    for (x, out, expected) in [
        (0, Some((7 << 32) | 3), vec![(0, 0)]),
        (1, Some((8 << 32) | 3), vec![(0, 1), (1, 1)]),
        (2, Some((9 << 32) | 3), vec![(0, 2), (1, 2), (2, 3)]),
        (3, Some(number(14)), vec![(0, 3), (1, 3), (2, 4), (3, 14)]),
        (4, Some(number(18)), vec![(0, 4), (2, 8), (3, 18)]),
        (u32::MAX, None, vec![(0, u32::MAX), (1, u32::MAX)]),
    ] {
        store.data_mut().clear();
        assert_eq!(run.call(&mut store, number(x)).ok(), out, "{x}");
        let writes = expected
            .into_iter()
            .map(|(k, v)| (number(k), number(v)))
            .collect::<Writes>();
        assert_eq!(store.data(), &writes, "{x}");
    }
}

#[test]
fn a_private_rejection_escapes_a_live_bounded_loop_before_the_next_write() {
    let mut p = program(
        r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracterror,assert_with_error,Env};
#[contracterror] #[derive(Copy,Clone)] #[repr(u32)]
pub enum Fault { High=4294967295 }
fn demand(e:&Env,i:u32,stop:u32)->u32 {
    assert_with_error!(e,i!=stop,Fault::High);
    i
}
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn run(e:Env,n:u32,stop:u32)->u32 {
        let mut i=0u32;
        #[bounded(3)] while i<n {
            let v=10u32+demand(&e,i,stop);
            e.storage().persistent().set(&i,&v);
            i+=1;
        }
        e.storage().persistent().set(&9u32,&i);
        i
    }
}",
    );
    let original = p.methods.clone();
    for goal in [
        crate::OptimizationGoal::Cpu,
        crate::OptimizationGoal::Memory,
    ] {
        p.defs.optimization = goal;
        let (wasm, layout) = encode(&p).unwrap();
        assert!(!fail_import(&wasm));
        assert!(layout
            .sites
            .iter()
            .flatten()
            .any(|s| matches!(s.action, Action::Propagate { depth, .. } if depth >= 2)));
        lift::decode(&mut p, &wasm).unwrap();
        for (method, before) in p.methods.iter().zip(&original) {
            assert_eq!(method.code, before.code, "{}", method.name);
        }

        // These are attempted writes before host rollback. A successful
        // third iteration must leave the bound check and final write live.
        type Writes = Vec<(i64, i64)>;
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::<Writes>::new(&engine);
        linker
            .func_wrap(
                "l",
                "_",
                |mut c: Caller<'_, Writes>, key: i64, value: i64, domain: i64| {
                    assert_eq!(domain, 1);
                    c.data_mut().push((key, value));
                    2i64
                },
            )
            .unwrap();
        let mut store = Store::new(&engine, Writes::new());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = instance
            .get_typed_func::<(i64, i64), i64>(&store, "run")
            .unwrap();
        assert!(run.call(&mut store, (number(3), 3)).is_err());
        assert!(store.data().is_empty());
        let high = (i64::from(u32::MAX) << 32) | 3;
        for (n, stop, outcome, completed) in [
            (3, 1, Some(high), 1),
            (3, 0, Some(high), 0),
            (3, 2, Some(high), 2),
            (4, 3, None, 3),
            (3, 3, Some(number(3)), 3),
            (0, 0, Some(number(0)), 0),
        ] {
            store.data_mut().clear();
            let actual = run.call(&mut store, (number(n), number(stop)));
            assert_eq!(actual.ok(), outcome, "{n}, {stop}");
            let mut writes = (0..completed)
                .map(|i| (number(i), number(10 + i)))
                .collect::<Writes>();
            if outcome == Some(number(n)) {
                writes.push((number(9), number(n)));
            }
            assert_eq!(store.data(), &writes, "{n}, {stop}");
        }
    }
}

#[test]
fn a_private_rejection_is_still_a_failed_path_in_the_checked_contract() {
    let source = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracterror,assert_with_error,Env};
#[contracterror] #[derive(Copy, Clone)] #[repr(u32)]
pub enum Reason { Empty = 5 }
fn demand(e:&Env,x:u32)->u32 {
    assert_with_error!(e,x!=0,Reason::Empty);
    x
}
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn run(e:Env,x:u32)->u32
        requires { x != 0 }
        traps_if { x == 0 }
        ensures { result == x }
    { demand(&e,x) }
}";
    let good = crate::compile(source, true).unwrap();
    assert!(!fail_import(&good.wasm));
    good.checks
        .unwrap()
        .verify_wasm(&good.wasm, None, None)
        .unwrap();
    for wrong in [
        source.replace("result == x", "result != x"),
        source.replace("x == 0", "x == 1"),
    ] {
        let bad = crate::compile(&wrong, true).unwrap();
        assert_eq!(good.wasm, bad.wasm);
        assert!(bad
            .checks
            .unwrap()
            .verify_wasm(&bad.wasm, None, None)
            .is_err());
    }
}

#[test]
fn token_uses_one_closed_convention_including_the_metadata_fallback() {
    let mut p = program(include_str!("../../../examples/sep41/token.rt"));
    let (bytes, layout) = encode(&p).unwrap();
    assert!(!fail_import(&bytes));
    for name in [
        "metadata",
        "decimals",
        "name",
        "symbol",
        "spend",
        "set_allowance",
        "transfer_from",
        "debit",
        "credit",
        "__constructor",
    ] {
        assert!(layout.errors.returns.contains(name), "{name}");
    }
    assert!(!layout.errors.returns.contains("read_balance"));
    lift::decode(&mut p, &bytes).unwrap();
}

#[test]
fn policy_propagates_an_exported_identity_check_without_the_failure_import() {
    let mut p = program(include_str!("../../../examples/rwa/policy.rt"));
    let original = p.methods.clone();
    for goal in [
        crate::OptimizationGoal::Cpu,
        crate::OptimizationGoal::Memory,
    ] {
        p.defs.optimization = goal;
        let (bytes, layout) = encode(&p).unwrap();
        assert!(!fail_import(&bytes));
        for name in ["verify_identity", "approve_recovery", "transferred"] {
            assert!(layout.errors.returns.contains(name), "{name}");
        }
        assert!(!layout.errors.returns.contains("recovery_target"));
        lift::decode(&mut p, &bytes).unwrap();
        for (method, before) in p.methods.iter().zip(&original) {
            assert_eq!(method.code, before.code, "{}", method.name);
        }
    }

    let spaces = linear::Space::plans(&p);
    let index = p
        .methods
        .iter()
        .position(|m| m.name == "verify_identity")
        .unwrap();
    let prologue = p.methods[index].code[0].clone();
    p.methods[index].code[0] = Step::Get(1);
    assert!(Plan::new(&p, &spaces).is_none());
    p.methods[index].code[0] = prologue;
    p.methods[index].code.pop();
    assert!(Plan::new(&p, &spaces).is_none());
}

#[test]
fn public_and_nested_unit_calls_keep_authentication_errors_and_effect_order() {
    let mut p = program(
        r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracterror,assert_with_error,Address,Env};
#[contracterror] #[derive(Copy, Clone)] #[repr(u32)]
pub enum Fault { Empty = 7 }
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn verify(e:Env,owner:Address,n:u32) {
        owner.require_auth();
        assert_with_error!(&e,n!=0,Fault::Empty);
        e.storage().persistent().set(&1u32,&n);
    }
    pub fn run(e:Env,owner:Address,n:u32) {
        e.storage().persistent().set(&0u32,&n);
        Self::verify(e.clone(),owner,n);
        e.storage().persistent().set(&2u32,&n);
    }
}",
    );
    let (bytes, layout) = encode(&p).unwrap();
    assert!(!fail_import(&bytes));
    assert!(layout.errors.returns.contains("run"));
    lift::decode(&mut p, &bytes).unwrap();

    // Record attempted effects before the real host's rollback. Auth
    // failure must remain a host trap, never a returned contract error.
    const OWNER: i64 = 77;
    const DENIED: i64 = (1 << 33) | 77;
    let engine = Engine::default();
    let module = Module::new(&engine, &bytes[..]).unwrap();
    let mut linker = Linker::<Vec<i64>>::new(&engine);
    linker
        .func_wrap("a", "0", |mut c: Caller<'_, Vec<i64>>, address: i64| {
            c.data_mut().push(address);
            if address == DENIED {
                return Err(wasmi::Error::new("not authorized"));
            }
            Ok(2i64)
        })
        .unwrap();
    linker
        .func_wrap(
            "l",
            "_",
            |mut c: Caller<'_, Vec<i64>>, key: i64, _: i64, domain: i64| {
                assert_eq!(domain, 1);
                c.data_mut().push(key);
                2i64
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Vec::new());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    for name in ["verify", "run"] {
        let call = instance
            .get_typed_func::<(i64, i64), i64>(&store, name)
            .unwrap();
        store.data_mut().clear();
        assert!(call.call(&mut store, (OWNER, 3)).is_err());
        assert!(store.data().is_empty());
        for (who, n, result) in [
            (DENIED, 0, None),
            (OWNER, 0, Some((7 << 32) | 3)),
            (OWNER, 1, Some(2)),
        ] {
            store.data_mut().clear();
            assert_eq!(call.call(&mut store, (who, number(n))).ok(), result);
            let mut trace = vec![];
            if name == "run" {
                trace.push(number(0));
            }
            trace.push(who);
            if result == Some(2) {
                trace.push(number(1));
                if name == "run" {
                    trace.push(number(2));
                }
            }
            assert_eq!(*store.data(), trace, "{name}, {who}, {n}");
        }
    }
}

#[test]
fn a_dynamic_failure_or_handle_observer_keeps_the_whole_original_call_chain() {
    for extra in [
        "pub fn dynamic(e:Env,n:u32){assert_with_error!(&e,n>0,Error::from_contract_error(n));}",
        "pub fn raw(e:Env)->u64{Bytes::new(&e).to_val().get_payload()}",
        "pub fn nested_reply(e:Env,n:u32)->Result<u32,Fault>{Ok(middle(&e,n))}",
    ] {
        let source = CHAIN
            .replace("impl C {", &format!("impl C {{ {extra}"))
            .replace("panic_with_error,Env", "panic_with_error,Error,Bytes,Env");
        let mut p = program(&source);
        let (bytes, layout) = encode(&p).unwrap();
        assert!(fail_import(&bytes), "{extra}");
        assert!(layout.errors.guards.is_empty());
        lift::decode(&mut p, &bytes).unwrap();
    }
}

#[test]
fn checked_exports_keep_scalar_client_calls_and_ordinary_public_successes() {
    for (source, names) in [
        (
            include_str!("../../../examples/vault/vault.rt"),
            ["priced_supply", "max_deposit"],
        ),
        (
            include_str!("../../../examples/rwa/rwa.rt"),
            ["admin", "transfer"],
        ),
        (
            include_str!("../../../examples/collectible/collectible.rt"),
            ["owner_of", "royalty_info"],
        ),
    ] {
        let mut p = program(source);
        let original = p.methods.clone();
        for mode in [
            crate::OptimizationGoal::Memory,
            crate::OptimizationGoal::Cpu,
        ] {
            p.defs.optimization = mode;
            let (bytes, layout) = encode(&p).unwrap();
            assert!(!fail_import(&bytes), "{names:?}");
            for name in names {
                assert!(layout.errors.returns.contains(name), "{name}");
            }
            lift::decode(&mut p, &bytes).unwrap();
            for (m, before) in p.methods.iter().zip(&original) {
                assert_eq!(m.code, before.code);
            }
        }
    }
}

#[test]
fn only_named_infallible_clients_with_a_checked_result_can_enter_the_plan() {
    let mut p = program(CHAIN);
    let spaces = linear::Space::plans(&p);
    let original = p.methods[0].code.clone();
    for (method, fallible, first, output, ret) in [
        (None, false, Ty::Address, Ty::Bool, Ty::Bool),
        (Some("invoke"), true, Ty::Address, Ty::Bool, Ty::Bool),
        (Some("invoke"), false, Ty::Val, Ty::Bool, Ty::Bool),
        (Some("invoke"), false, Ty::Address, Ty::Val, Ty::Val),
        (Some("invoke"), false, Ty::Address, Ty::U32, Ty::Bool),
    ] {
        p.methods[0].code = original.clone();
        p.methods[0].code.push(Step::Call(Call {
            op: Op::External(Invocation {
                method: method.map(Into::into),
                fallible,
                output,
            }),
            args: vec![first],
            ret,
        }));
        assert!(Plan::new(&p, &spaces).is_none());
    }
    assert!(!distinct(&Ty::Val.optional(), &p.defs));
    assert!(!distinct(&Ty::Error.optional(), &p.defs));
}

#[test]
fn nested_client_failure_and_bad_reply_cannot_reach_a_later_write() {
    let mut p = program(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,contracterror,assert_with_error,token,Address,Env};
        #[contracterror] #[derive(Copy,Clone)] #[repr(u32)] pub enum Failure {Empty=17}
        #[contract] pub struct Token;
        #[contractimpl] impl Token {
            pub fn read(e:Env,target:Address)->u32 {
                let n=token::TokenClient::new(&e,&target).decimals();
                assert_with_error!(&e,n!=0,Failure::Empty);
                n
            }
            pub fn run(e:Env,target:Address)->u32 {
                let n=Self::read(e.clone(),target);
                e.storage().persistent().set(&1u32,&n);
                n
            }
        }",
    );
    for goal in [
        crate::OptimizationGoal::Cpu,
        crate::OptimizationGoal::Memory,
    ] {
        p.defs.optimization = goal;
        let (bytes, _) = encode(&p).unwrap();
        assert!(!fail_import(&bytes));
        lift::decode(&mut p, &bytes).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).unwrap();
        type Trace = (Option<i64>, Vec<i64>);
        let mut linker = Linker::<Trace>::new(&engine);
        linker.func_wrap("v", "_", || 75i64).unwrap();
        linker.func_wrap("v", "g", |_: i64, _: i64| 75i64).unwrap();
        linker
            .func_wrap(
                "d",
                "_",
                |mut c: Caller<'_, Trace>, address: i64, _name: i64, vector: i64| {
                    assert_eq!((address, vector), (77, 75));
                    c.data_mut().1.push(address);
                    c.data().0.ok_or_else(|| wasmi::Error::new("callee failed"))
                },
            )
            .unwrap();
        linker
            .func_wrap(
                "l",
                "_",
                |mut c: Caller<'_, Trace>, key: i64, n: i64, kind: i64| {
                    assert_eq!((key, kind), (number(1), 1));
                    c.data_mut().1.push(n);
                    2i64
                },
            )
            .unwrap();
        for (reply, want) in [
            (None, None),
            (Some(2), None),
            (Some(3), None),
            (Some(number(0)), Some((17 << 32) | 3)),
            (Some(number(4)), Some(number(4))),
        ] {
            let mut store = Store::new(&engine, (reply, vec![]));
            let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
            let f = vm.get_typed_func::<i64, i64>(&store, "run").unwrap();
            let out = f.call(&mut store, 77);
            if reply.is_none() {
                assert!(out
                    .as_ref()
                    .unwrap_err()
                    .to_string()
                    .contains("callee failed"));
            }
            assert_eq!(out.ok(), want);
            assert_eq!(
                store.data().1,
                if want == Some(number(4)) {
                    vec![77, number(4)]
                } else {
                    vec![77]
                }
            );
        }
    }
}

#[test]
fn only_declared_typed_guards_and_disjoint_returns_can_change_convention() {
    let mut p = program(CHAIN);
    let defs = &p.defs;
    let mut c = Call {
        op: Op::Guard(Some(7), Some("Fault".into())),
        args: vec![Ty::Bool],
        ret: Ty::Void,
    };
    assert!(literal(defs, &c, &[], Some(&Step::Drop)));
    assert!(!literal(defs, &c, &[], Some(&Step::Return)));
    c.ret = Ty::U32;
    assert!(!literal(defs, &c, &[], Some(&Step::Drop)));
    let never = Expr::literal(Ty::Bool, 0).code;
    assert!(literal(defs, &c, &never, None));
    for ty in [
        Ty::Error,
        Ty::Val,
        Ty::Named("Fault".into()),
        Ty::U32.optional(),
    ] {
        c.ret = ty;
        assert!(!literal(defs, &c, &never, None));
    }
    c.ret = Ty::Void;
    for op in [
        Op::Guard(None, None),
        Op::Guard(Some(7), None),
        Op::Guard(Some(12), Some("Fault".into())),
        Op::Guard(Some(7), Some("Unknown".into())),
    ] {
        c.op = op;
        assert!(!literal(defs, &c, &[], Some(&Step::Drop)));
    }
    let spaces = linear::Space::plans(&p);
    p.defs.functions.get_mut("leaf").unwrap().public = true;
    assert!(Plan::new(&p, &spaces).is_none());
    p.defs.functions.get_mut("leaf").unwrap().public = false;
    let mut code = p.methods[0].code.clone();
    for op in [
        Op::Host("fail_with_error".into()),
        Op::Host("try_call".into()),
        Op::External(Invocation {
            method: None,
            fallible: false,
            output: Ty::Val,
        }),
    ] {
        let mut raw = c.clone();
        raw.op = op;
        code.push(Step::Block(vec![Step::Call(raw)]));
        p.methods[0].code = code.clone();
        assert!(Plan::new(&p, &spaces).is_none());
        code.pop();
    }
}

#[test]
fn replay_binds_the_error_bits_saved_return_word_and_escape_depth() {
    use wasm_encoder::Encode;
    let p = program(CHAIN);
    let (_, layout) = encode(&p).unwrap();
    let plan = &layout.errors;
    let id = plan
        .guards
        .iter()
        .position(|g| matches!(g.op, Op::Guard(Some(7), _)) && g.ret == Ty::Void)
        .unwrap();
    let mut reject_bytes = vec![];
    for op in [
        I::I64Eqz,
        I::If(Block::Empty),
        I::I64Const((7 << 32) | 3),
        I::Return,
        I::End,
    ] {
        op.encode(&mut reject_bytes);
    }
    let reject = |data: &[u8], id, drop| {
        let mut input = OperatorsReader::new(wasmparser::BinaryReader::new(data, 0));
        plan.lift_guard(&mut input, &mut vec![], id, drop)
    };
    assert!(reject(&reject_bytes, id, true).is_ok());
    assert!(reject(&reject_bytes, id, false).is_err());
    assert!(reject(&reject_bytes, usize::MAX, true).is_err());
    for i in 0..reject_bytes.len() {
        let mut wrong = reject_bytes.clone();
        wrong[i] ^= 1;
        assert!(reject(&wrong, id, true).is_err(), "byte {i}");
    }
    // local.tee 1, local.get 1, i32.wrap_i64, i32.const 3, i32.eq,
    // br_if 2. A different depth can trap or execute a caller's effects.
    let pass = [0x22, 1, 0x20, 1, 0xa7, 0x41, 3, 0x46, 0x0d, 2];
    let propagate = |data: &[u8], name: &str| {
        let mut input = OperatorsReader::new(wasmparser::BinaryReader::new(data, 0));
        plan.lift_propagation(&mut input, &[Step::Invoke(name.into())], 1, 2)
    };
    assert!(propagate(&pass, "leaf").is_ok());
    assert!(propagate(&pass, "unknown").is_err());
    for i in 0..pass.len() {
        let mut wrong = pass;
        wrong[i] ^= 1;
        assert!(propagate(&wrong, "leaf").is_err(), "byte {i}");
    }
}
