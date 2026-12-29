use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Linker, Module, Store};

fn program() -> Program {
    let mut p = crate::soroban::build(include_str!("../parity/cross/contract.rt")).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p.defs.optimization = OptimizationGoal::Memory;
    p
}

#[test]
fn nested_reply_paths_read_only_the_current_success_or_error() {
    let mut p = program();
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!((layout.imports, layout.mutable_globals), (2, 2));
    lift::decode(&mut p, &wasm).unwrap();
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    for field in ["0", "_"] {
        linker
            .func_wrap(
                "d",
                field,
                |mut c: Caller<'_, (i64, u32)>, id: i64, method: i64, args: i64| {
                    assert_eq!((id, method, args), (77, 14, 75));
                    c.data_mut().1 += 1;
                    c.data().0
                },
            )
            .unwrap();
    }
    let mut store = Store::new(&engine, (0i64, 0u32));
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let get = |name| {
        instance
            .get_typed_func::<(i64, i64, i64), i64>(&store, name)
            .unwrap()
    };
    let attempted = get("attempted");
    let classify = get("classify");
    let u32val = |n: i64| n << 32 | 4;
    for (reply, success, want) in [
        (u32val(91), 1, 91),
        (2, 1, 11),
        (3, 0, 12),
        (0x103, 0, 12),
        (5, 1, 11),
        (u32val(u32::MAX.into()), 1, i64::from(u32::MAX)),
        (u32val(0), 1, 0),
    ] {
        *store.data_mut() = (reply, 0);
        assert_eq!(attempted.call(&mut store, (77, 14, 75)).unwrap(), success);
        assert_eq!(
            classify.call(&mut store, (77, 14, 75)).unwrap(),
            u32val(want)
        );
        assert_eq!(store.data().1, 2);
    }
    assert!(classify.call(&mut store, (2, 14, 75)).is_err());
    assert_eq!(store.data().1, 2);
    assert_eq!(
        instance.get_memory(&store, "memory").unwrap().size(&store),
        0
    );
}

#[test]
fn an_outer_error_never_reads_the_inner_payload_from_a_previous_invocation() {
    let mut p = crate::soroban::build(
        r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl};
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn classify(outer:bool,inner:bool,n:u32)->u32 {
        let reply:Result<Result<u32,bool>,u32>=if outer {
            Ok(if inner { Ok(n) } else { Err(n==0) })
        } else { Err(n) };
        match reply {
            Ok(value)=>match value {
                Ok(x)=>x,
                Err(flag)=>if flag { 1u32 } else { 2u32 },
            },
            Err(x)=>x+1,
        }
    }
}",
    )
    .unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p.defs.optimization = OptimizationGoal::Memory;
    let original = p.methods.clone();
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!((layout.imports, layout.mutable_globals), (0, 2));
    lift::decode(&mut p, &wasm).unwrap();
    for (method, source) in p.methods.iter().zip(original) {
        assert_eq!(method.code, source.code);
    }
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let classify = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "classify")
        .unwrap();
    // Only the outer Ok arm makes an inner pair. Reuse the instance so
    // an inactive payload can be zero, a U32 or a Bool from a prior call.
    let word = |n: u32| (i64::from(n) << 32) | 4;
    for (outer, inner, n, expected) in [
        (0, 1, 7, 8),
        (1, 1, u32::MAX, u32::MAX),
        (0, 0, 8, 9),
        (1, 0, 0, 1),
        (0, 1, 9, 10),
        (1, 0, 4, 2),
        (0, 0, 10, 11),
        (1, 1, 0, 0),
    ] {
        assert_eq!(
            classify.call(&mut store, (outer, inner, word(n))).unwrap(),
            word(expected)
        );
    }
    assert!(classify.call(&mut store, (0, 1, word(u32::MAX))).is_err());
}

#[test]
fn muxed_transfers_keep_the_argument_vector_and_pack_both_reply_layers() {
    #[derive(Default)]
    struct Frame {
        auth: Vec<i64>,
        args: Vec<i64>,
        called: bool,
        reply: i64,
    }
    // Relative object handles 0, 1, 2 are the three public arguments.
    const ASSET: i64 = 77;
    const FROM: i64 = (1 << 33) | 77;
    const AMOUNT: i64 = (17 << 8) | 11;
    let vector = |n: usize| ((3 + n as i64) << 33) | 75;
    let mut p = crate::soroban::build(include_str!("../parity/tokens/contract.rt")).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let engine = Engine::default();
    let getter = |wasm: &[u8]| {
        let (_, ns, field, ..) = *host::get("vec_get").unwrap();
        let module = Module::new(&engine, wasm).unwrap();
        module
            .imports()
            .any(|i| (i.module(), i.name()) == (ns, field))
    };
    assert!(getter(&encode(&p).unwrap().0));
    p.defs.optimization = OptimizationGoal::Memory;
    let original = p.methods.clone();
    let (wasm, _) = encode(&p).unwrap();
    assert!(!getter(&wasm));
    lift::decode(&mut p, &wasm).unwrap();
    for (method, source) in p.methods.iter().zip(original) {
        assert_eq!(method.code, source.code);
    }

    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::<Frame>::new(&engine);
    // Other entries in this same module need direct calls and long symbols.
    linker
        .func_wrap("d", "_", |_: i64, _: i64, _: i64| -> i64 { unreachable!() })
        .unwrap();
    linker
        .func_wrap("b", "j", |_: i64, _: i64| -> i64 { unreachable!() })
        .unwrap();
    linker
        .func_wrap("a", "0", |mut c: Caller<'_, Frame>, addr: i64| {
            c.data_mut().auth.push(addr);
            2i64
        })
        .unwrap();
    linker
        .func_wrap("v", "g", move |c: Caller<'_, Frame>, pos: i64, n: i64| {
            assert_eq!(c.data().auth, [FROM]);
            assert_eq!((pos, n), (4, 4));
            vector(0)
        })
        .unwrap();
    linker
        .func_wrap(
            "v",
            "6",
            move |mut c: Caller<'_, Frame>, v: i64, item: i64| {
                assert_eq!(v, vector(c.data().args.len()));
                c.data_mut().args.push(item);
                vector(c.data().args.len())
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "d",
            "0",
            move |mut c: Caller<'_, Frame>, asset: i64, method: i64, args: i64| {
                assert_eq!((asset, method & 255, args), (ASSET, 14, vector(3)));
                assert!(!c.data().called);
                c.data_mut().called = true;
                c.data().reply
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Frame::default());
    let guest = linker.instantiate_and_start(&mut store, &module).unwrap();
    for name in ["attempt", "asset_maybe_transfer"] {
        let invoke = guest
            .get_typed_func::<(i64, i64, i64, i64), i64>(&store, name)
            .unwrap();
        for tag in [77, 78] {
            let to = (2i64 << 33) | tag;
            // Void success, wrong return type, invocation error, then a
            // success after both failures using the same private globals.
            for (reply, ok) in [(2, 1), (4, 0), (3, 0), (2, 1)] {
                *store.data_mut() = Frame {
                    reply,
                    ..Frame::default()
                };
                assert_eq!(
                    invoke.call(&mut store, (ASSET, FROM, to, AMOUNT)).unwrap(),
                    ok
                );
                assert!(store.data().called);
                assert_eq!(store.data().auth, [FROM]);
                assert_eq!(store.data().args, [FROM, to, AMOUNT]);
            }
        }
        *store.data_mut() = Frame::default();
        assert!(invoke.call(&mut store, (ASSET, FROM, 75, AMOUNT)).is_err());
        assert!(store.data().auth.is_empty() && !store.data().called);
    }
    assert_eq!(guest.get_memory(&store, "memory").unwrap().size(&store), 0);
}

#[test]
fn repeated_calls_escaping_values_and_ambiguous_projections_are_rejected() {
    let ty = Ty::LocalResult(Box::new(Ty::U32), Box::new(Ty::Error));
    let make = Step::Call(Call {
        op: Op::Pack(vec![]),
        args: vec![Ty::Bool, Ty::U32],
        ret: ty.clone(),
    });
    let field = |key: &str, ret| {
        Step::Call(Call {
            op: Op::Field(key.into()),
            args: vec![ty.clone()],
            ret,
        })
    };
    let scan = |code: Code| Results::default().scan(&code, &mut BTreeSet::new());
    assert!(scan(vec![
        Step::If(vec![make.clone()], vec![make.clone()]),
        field("0", Ty::Bool)
    ])
    .is_some());
    for code in [
        vec![make.clone(), make.clone()],
        vec![Step::Block(vec![make.clone()]), make.clone()],
        vec![Step::If(vec![make.clone()], vec![]), make.clone()],
        vec![make.clone(), Step::Invoke("other".into())],
        vec![Step::While(vec![], vec![make.clone()])],
        vec![field("0", Ty::Bool)],
        vec![make.clone(), field("1", Ty::Val)],
        vec![make.clone(), field("0", Ty::U32)],
        vec![make.clone(), field("2", Ty::U32)],
        vec![
            make.clone(),
            Step::Call(Call {
                op: Op::Representation,
                args: vec![ty.clone()],
                ret: Ty::Val,
            }),
        ],
    ] {
        assert!(scan(code).is_none());
    }
    assert!(!allowed(&Ty::Vec(Box::new(ty))));
    assert!(!allowed(&Ty::LocalResult(
        Box::new(Ty::U32),
        Box::new(Ty::U32)
    )));
}

#[test]
fn a_status_alone_needs_no_slot_and_a_full_bank_keeps_the_payload_on_the_host() {
    let mut p = program();
    p.methods.retain(|m| m.name == "attempted");
    let mut spaces = Space::plans(&p);
    let mut layout = Layout::default();
    layout.register_results(&p, &mut spaces);
    assert!(layout.globals.is_empty() && !spaces[0].packed.is_empty());
    let mut p = program();
    p.methods.retain(|m| m.name == "classify");
    let mut spaces = Space::plans(&p);
    let mut layout = Layout {
        globals: vec![0; 16],
        ..Default::default()
    };
    layout.register_results(&p, &mut spaces);
    assert!(spaces[0].packed.is_empty());
    assert_eq!(layout.globals.len(), 16);
    let mut pool = Pool::default();
    let mut body = Body::new(&mut pool, &mut layout, &p.defs, 1);
    assert!(!body.registered_result(&Call {
        op: Op::Check,
        args: vec![Ty::Bool],
        ret: Ty::Bool
    }));
}
