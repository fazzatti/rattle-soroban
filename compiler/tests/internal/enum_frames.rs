use super::*;
use crate::OptimizationGoal;
use adapters::u32val;
use wasmi::{Caller, Engine, Linker, Module, Store};

fn build(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

const CHAIN: &str = include_str!("../parity/chains/contract.rt");
const TICKET: &str = include_str!("../parity/tickets/contract.rt");

fn plans(p: &Program) -> Vec<Space> {
    let mut s = Space::plans(p);
    Space::prepare_writebacks(p, &mut s);
    Space::plan_records(p, &mut s);
    s
}

#[test]
fn boxed_tails_and_functional_updates_keep_their_own_words() {
    for opt in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let mut p = build(CHAIN);
        p.defs.optimization = opt;
        let spaces = plans(&p);
        let mut slots = spaces
            .iter()
            .flat_map(|s| s.offsets.iter().copied())
            .collect::<Vec<_>>();
        slots.sort_unstable();
        assert!(slots.len() >= 5, "{slots:?}");
        assert!(slots.windows(2).all(|a| a[0].0 + 8 * a[0].1 <= a[1].0));
        let (wasm, layout) = encode(&p).unwrap();
        assert_eq!(layout.imports, 0);
        let registers = opt == OptimizationGoal::Memory;
        assert_eq!(layout.mutable_globals > 0, registers, "{slots:?}");
        if registers {
            assert_eq!(layout.enum_slots.len(), slots.len());
            assert_eq!(
                layout.mutable_globals,
                slots.iter().map(|x| x.1).sum::<usize>()
            );
        }
        lift::decode(&mut p, &wasm).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        assert_eq!(memory.size(&store), u64::from(!registers));
        for name in ["follow", "revise"] {
            let f = instance
                .get_typed_func::<(i64, i64, i64), i64>(&store, name)
                .unwrap();
            for (a, b) in [(0, u32::MAX), (u32::MAX, 0), (3, 7)] {
                for flag in [false, true] {
                    let (x, y) = (u32val(a as usize), u32val(b as usize));
                    assert_eq!(
                        f.call(&mut store, (x, y, i64::from(flag))).unwrap(),
                        if flag { y } else { x }
                    );
                }
            }
        }
    }
}

#[test]
fn only_the_public_tuple_of_a_three_variant_record_is_materialized_as_a_vector() {
    let mut p = build(TICKET);
    p.defs.optimization = OptimizationGoal::Cpu;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, 1);
    lift::decode(&mut p, &wasm).unwrap();
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    let (_, module_id, name, ..) = *host::get("vec_new_from_linear_memory").unwrap();
    linker
        .func_wrap(
            module_id,
            name,
            |mut c: Caller<'_, Vec<[i64; 2]>>, ptr: i64, len: i64| {
                assert_eq!(len, u32val(2));
                let a = (ptr as u64 >> 32) as usize;
                let m = c.get_export("memory").unwrap().into_memory().unwrap();
                let data = m.data(&c);
                let pair = std::array::from_fn(|i| {
                    i64::from_le_bytes(data[a + 8 * i..a + 8 * i + 8].try_into().unwrap())
                });
                c.data_mut().push(pair);
                75i64
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, Vec::new());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "settle")
        .unwrap();
    for bal in [0, 17, u32::MAX as usize] {
        for qty in [0, 8, 18, u32::MAX as usize] {
            for kind in [0, 1, 2, 3] {
                let expected = match kind {
                    1 => [bal - qty.min(bal), qty.min(bal)],
                    2 => [bal, 0],
                    _ => [0, 0],
                };
                let got = f
                    .call(&mut store, (u32val(bal), u32val(qty), u32val(kind)))
                    .unwrap();
                assert_eq!(
                    (got, store.data().as_slice()),
                    (75, &[expected.map(u32val)][..])
                );
                store.data_mut().clear();
            }
        }
    }
}

#[test]
fn registers_preserve_different_variant_widths_and_public_return_order() {
    let mut p = build(TICKET);
    p.defs.optimization = OptimizationGoal::Memory;
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, 2);
    assert!(layout.mutable_globals > 0);
    lift::decode(&mut p, &wasm).unwrap();
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    let (_, m, f, ..) = *host::get("vec_new").unwrap();
    linker.func_wrap(m, f, || 75i64).unwrap();
    let (_, m, f, ..) = *host::get("vec_push_back").unwrap();
    linker
        .func_wrap(m, f, |mut c: Caller<'_, Vec<i64>>, v: i64, x: i64| {
            assert_eq!(v, 75);
            c.data_mut().push(x);
            v
        })
        .unwrap();
    let mut store = Store::new(&engine, Vec::new());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "settle")
        .unwrap();
    for (kind, expected) in [(1, [8, 9]), (0, [0, 0]), (2, [17, 0]), (1, [8, 9])] {
        let args = (u32val(17), u32val(9), u32val(kind));
        assert_eq!(f.call(&mut store, args).unwrap(), 75);
        assert_eq!(store.data(), &expected.map(u32val));
        store.data_mut().clear();
    }
    assert_eq!(
        instance.get_memory(&store, "memory").unwrap().size(&store),
        0
    );
}

#[test]
fn too_many_constructors_or_words_retain_the_entire_page_plan() {
    let p = build(TICKET);
    for extra in [vec![(1024, 25)], vec![(1024, 1); 9]] {
        let mut s = plans(&p);
        let id = s.iter().position(|s| !s.offsets.is_empty()).unwrap();
        s[id].offsets.extend(extra);
        let mut layout = Layout::default();
        layout.register_enums(&p.defs, &mut s);
        assert!(layout.globals.is_empty() && layout.enum_slots.is_empty());
        assert!(s[id].bytes > 0 && s.iter().all(|s| !s.in_globals));
    }
}

fn scenario(p: &Program) -> Plan<'_> {
    let uses = p
        .methods
        .iter()
        .map(|m| {
            let mut used = Uses::default();
            used.scan(&m.code);
            used
        })
        .collect();
    Plan { program: p, uses }
}

#[test]
fn repeated_activations_observers_and_other_reservations_prevent_aliasing() {
    let p = build(TICKET);
    let plan = scenario(&p);
    let id = p.methods.iter().position(|m| m.name == "settle").unwrap();
    let pack = plan.uses[id]
        .calls
        .iter()
        .copied()
        .find(|c| wide(&p.defs, &c.ret))
        .unwrap();
    let ty = &pack.ret;
    assert!(wide(&p.defs, ty));
    let mut spaces: Vec<_> = p.methods.iter().map(|_| Space::default()).collect();
    let mut cursor = 65536;
    let group: Vec<_> = (0..spaces.len())
        .filter(|&i| p.methods[i].name != "status")
        .collect();
    assert_eq!(plan.local_enum(&group, ty, &mut spaces, &mut cursor), None);
    assert!(spaces
        .iter()
        .all(|s| s.records.is_empty() && s.offsets.is_empty()));
    cursor = 16;
    spaces[id].observes_handles = true;
    assert_eq!(plan.local_enum(&group, ty, &mut spaces, &mut cursor), None);
    spaces[id].observes_handles = false;
    spaces[id].offsets.push_back((0, 2));
    assert_eq!(plan.local_enum(&group, ty, &mut spaces, &mut cursor), None);
    spaces[id].offsets.clear();
    assert_eq!(cursor, 16);
    assert_eq!(
        plan.local_enum(&group, ty, &mut spaces, &mut cursor),
        Some(())
    );
    assert!(cursor > 16);
    assert!(spaces
        .iter()
        .flat_map(|s| &s.offsets)
        .all(|(offset, _)| *offset >= 16));
    for op in [
        Op::Field("0".into()),
        Op::Field("3".into()),
        Op::Field("owner".into()),
        Op::Convert,
    ] {
        let call = Call {
            op,
            args: vec![ty.clone()],
            ret: Ty::Bool,
        };
        assert_eq!(classify(&p.defs, ty, &call), None);
    }
    let mut mutated = build(TICKET);
    for steps in [
        vec![Step::Invoke("settle".to_owned())],
        vec![Step::Invoke("absent".to_owned())],
        vec![Step::While(vec![], vec![])],
        vec![
            Step::Invoke("status".to_owned()),
            Step::Invoke("status".to_owned()),
        ],
    ] {
        mutated.methods[id].code = steps;
        let attempt = scenario(&mutated);
        let names = mutated
            .methods
            .iter()
            .enumerate()
            .map(|(i, m)| (m.name.as_str(), i))
            .collect();
        assert!(!attempt.once(&[id], &names));
    }
}

#[test]
fn only_the_unreachable_match_default_can_be_skipped() {
    for source in [CHAIN, TICKET] {
        check_match_default(&build(source));
    }
}

fn check_match_default(p: &Program) {
    let owner = scenario(p)
        .uses
        .into_iter()
        .flat_map(|u| u.calls)
        .find(|c| wide(&p.defs, &c.ret))
        .unwrap()
        .ret
        .clone();
    for flag in ["0", "1"] {
        let code = vec![
            Step::Call(Call {
                op: Op::Literal(flag.into()),
                args: vec![],
                ret: Ty::Bool,
            }),
            Step::Call(Call {
                op: Op::Assert,
                args: vec![Ty::Bool],
                ret: owner.clone(),
            }),
        ];
        let mut u = Uses::default();
        u.scan(&code);
        assert_eq!(u.calls.len(), if flag == "0" { 1 } else { 2 });
    }
}

#[test]
fn active_enum_slots_do_not_capture_an_unrelated_tuple_projection() {
    let p = build(CHAIN);
    let mut layout = Layout::default();
    layout.register_enums(&p.defs, &mut plans(&p));
    assert!(!layout.enum_slots.is_empty());
    let mut pool = Pool::default();
    let mut body = Body::new(&mut pool, &mut layout, &p.defs, 1);
    let call = Call {
        op: Op::Field("1".into()),
        args: vec![Ty::Tuple(vec![Ty::Bool, Ty::U32])],
        ret: Ty::U32,
    };
    assert!(!body.enum_register_access(&call));
    assert!(body.code.ops.is_empty());
}

#[test]
fn vector_edges_and_leaking_carriers_are_never_descriptors() {
    let p = build(include_str!("../parity/parcels/contract.rt"));
    assert!(plans(&p)
        .iter()
        .flat_map(|s| &s.records)
        .all(|c| p.defs.enum_layout(&c.ret).is_none()));
    let p = build(TICKET);
    let plan = scenario(&p);
    let owner = plan
        .uses
        .iter()
        .flat_map(|u| &u.calls)
        .find(|c| wide(&p.defs, &c.ret))
        .unwrap()
        .ret
        .clone();
    for call in [
        Call {
            op: Op::Pack(vec![]),
            args: vec![Ty::U32, Ty::Bool],
            ret: owner.clone(),
        },
        Call {
            op: Op::Host("vec_push_back".into()),
            args: vec![Ty::U32, owner.clone()],
            ret: Ty::U32,
        },
        Call {
            op: Op::Representation,
            args: vec![owner.clone()],
            ret: Ty::U32,
        },
    ] {
        assert_eq!(classify(&p.defs, &owner, &call), None);
    }
}
