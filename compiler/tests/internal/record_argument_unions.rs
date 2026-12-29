use super::*;
use soroban_env_common::Symbol;

const CODE: i64 = 1 << 32 | 75;
const MAP: i64 = 3 << 32 | 76;
const OWNER: i64 = 5 << 32 | 77;
const LABEL: i64 = 7 << 32 | 73;
const EXTERNAL: i64 = 9 << 32 | 74;
const BYTES: i64 = 11 << 32 | 72;

struct Input {
    tag: i64,
    len: usize,
    payload: i64,
    bytes: usize,
    fields: Vec<i64>,
    calls: Vec<&'static str>,
}

fn small(name: &str) -> i64 {
    Symbol::try_from_small_str(name)
        .unwrap()
        .to_val()
        .get_payload() as i64
}

fn link(engine: &Engine, module: &Module) -> Linker<Input> {
    let mut linker = Linker::<Input>::new(engine);
    for import in module.imports() {
        let name = host::IMPORTS
            .iter()
            .find(|h| (h.1, h.2) == (import.module(), import.name()))
            .unwrap()
            .0;
        assert!(!matches!(
            name,
            "vec_put" | "map_new_from_linear_memory" | "map_get"
        ));
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut caller, args, out| {
                    caller.data_mut().calls.push(name);
                    let raw = |i: usize| args[i].i64().unwrap();
                    let num = |i| {
                        assert_eq!(raw(i) as u32, 4);
                        (raw(i) as u64 >> 32) as usize
                    };
                    let mem = caller.get_export("memory").unwrap().into_memory().unwrap();
                    let names = |pos: usize, expected: &[&str]| {
                        let data = mem.data(&caller);
                        for (i, key) in expected.iter().enumerate() {
                            let p = pos + i * 8;
                            let start =
                                u32::from_le_bytes(data[p..p + 4].try_into().unwrap()) as usize;
                            let len =
                                u32::from_le_bytes(data[p + 4..p + 8].try_into().unwrap()) as usize;
                            assert_eq!(&data[start..start + len], key.as_bytes());
                        }
                    };
                    let value = match name {
                        "vec_len" => {
                            assert_eq!(raw(0), CODE);
                            u32val(caller.data().len)
                        }
                        "vec_get" => {
                            assert_eq!(raw(0), CODE);
                            [caller.data().tag, caller.data().payload][num(1)]
                        }
                        "symbol_index_in_linear_memory" => {
                            names(num(1), &["ExternalRef", "Wasm"]);
                            assert_eq!(num(2), 2);
                            match raw(0) {
                                EXTERNAL => u32val(0),
                                tag if tag == small("Wasm") => u32val(1),
                                _ => return Err(wasmi::Error::new("unknown case")),
                            }
                        }
                        "symbol_new_from_linear_memory" => {
                            assert_eq!(&mem.data(&caller)[num(0)..num(0) + num(1)], b"ExternalRef");
                            EXTERNAL
                        }
                        "obj_cmp" => i64::from(raw(0) != raw(1)),
                        "bytes_len" => {
                            assert_eq!(raw(0), BYTES);
                            u32val(caller.data().bytes)
                        }
                        "sparse_map_unpack_to_linear_memory" => {
                            assert_eq!(raw(0), MAP);
                            match num(3) {
                                2 => names(num(1), &["owner", "tag"]),
                                3 => names(num(1), &["args", "contract", "fn_name"]),
                                _ => panic!(),
                            }
                            assert_eq!(num(3), caller.data().fields.len());
                            for i in 0..num(3) {
                                let word = caller.data().fields[i].to_le_bytes();
                                mem.write(&mut caller, num(2) + 8 * i, &word).unwrap();
                            }
                            2
                        }
                        _ => panic!("unexpected call: {name}"),
                    };
                    out[0] = wasmi::Val::I64(value);
                    Ok(())
                },
            )
            .unwrap();
    }
    linker
}

#[test]
fn routing_checks_the_active_payload_once_and_keeps_both_public_abis() {
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let mut p = program(include_str!("../parity/routing/contract.rt"));
        p.defs.optimization = goal;
        let original = p.methods.clone();
        let wasm = emit(&p).unwrap();
        lift::decode(&mut p, &wasm).unwrap();
        for (m, before) in p.methods.iter().zip(original) {
            assert_eq!(m.code, before.code, "{}", m.name);
        }
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut store = Store::new(
            &engine,
            Input {
                tag: EXTERNAL,
                len: 2,
                payload: MAP,
                bytes: 32,
                fields: vec![OWNER, LABEL],
                calls: vec![],
            },
        );
        let guest = link(&engine, &module)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let owner = guest
            .get_typed_func::<i64, i64>(&store, "code_owner")
            .unwrap();
        assert_eq!(owner.call(&mut store, CODE).unwrap(), OWNER);
        let calls = &store.data().calls;
        assert_eq!(calls.iter().filter(|&&s| s == "vec_get").count(), 2);
        assert_eq!(
            calls
                .iter()
                .filter(|&&s| s == "sparse_map_unpack_to_linear_memory")
                .count(),
            1
        );
        for (tag, len, payload, fields) in [
            (EXTERNAL, 0, MAP, [OWNER, LABEL]),
            (EXTERNAL, 1, MAP, [OWNER, LABEL]),
            (EXTERNAL, 3, MAP, [OWNER, LABEL]),
            (EXTERNAL, 2, OWNER, [OWNER, LABEL]),
            (EXTERNAL, 2, MAP, [OWNER, 2]),
            (EXTERNAL, 2, MAP, [LABEL, LABEL]),
            (small("Other"), 2, MAP, [OWNER, LABEL]),
            (2, 2, MAP, [OWNER, LABEL]),
        ] {
            let state = store.data_mut();
            state.tag = tag;
            state.len = len;
            state.payload = payload;
            state.fields = fields.to_vec();
            assert!(owner.call(&mut store, CODE).is_err());
        }
        let state = store.data_mut();
        state.tag = small("Wasm");
        state.payload = BYTES;
        state.calls.clear();
        assert_eq!(owner.call(&mut store, CODE).unwrap(), 2);
        assert!(!store
            .data()
            .calls
            .contains(&"sparse_map_unpack_to_linear_memory"));
        store.data_mut().bytes = 31;
        assert!(owner.call(&mut store, CODE).is_err());

        let selector = guest
            .get_typed_func::<i64, i64>(&store, "selector")
            .unwrap();
        for (args, contract, name, value) in [
            (CODE, OWNER, small("read"), Some(small("read"))),
            (CODE, OWNER, EXTERNAL, Some(EXTERNAL)),
            (2, OWNER, EXTERNAL, None),
            (CODE, 2, EXTERNAL, None),
            (CODE, OWNER, LABEL, None),
        ] {
            store.data_mut().fields = vec![args, contract, name];
            assert_eq!(selector.call(&mut store, MAP).ok(), value);
        }
    }
}

#[test]
fn conflicting_payloads_retain_the_checked_host_union() {
    let mut p = program(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract, contracttype, contractimpl};
        #[contracttype] pub struct Row { pub a: u32 }
        #[contracttype] pub enum Packet { One(Row), Number(u32), Empty }
        #[contracttype] pub enum Ambiguous { One(Row), Two(Row) }
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn read(p:Packet)->u32 {
                match p { Packet::One(r) => r.a, Packet::Number(_) => 1, Packet::Empty => 0 }
            }
            pub fn escape(p:Packet)->Option<Row> {
                match p { Packet::One(r) => Some(r), Packet::Number(_) => None, Packet::Empty => None }
            }
            pub fn both(p:Packet)->u32 {
                match p { Packet::One(r) => r.a, Packet::Number(n) => n, Packet::Empty => 0 }
            }
            pub fn mixed(p:Packet, other:Row)->u32 {
                match p { Packet::One(r) => r.a, Packet::Number(_) => other.a, Packet::Empty => 0 }
            }
            pub fn ambiguous(p:Ambiguous)->u32 {
                match p { Ambiguous::One(r) => r.a, Ambiguous::Two(r) => r.a }
            }
            pub fn scalar(x:u32)->u32 { x }
        }",
    );
    let spaces = plans(&p);
    let read = position(&p, "read");
    assert_eq!(spaces[read].offsets.len(), 1);
    for name in ["escape", "both", "mixed", "ambiguous"] {
        assert!(spaces[position(&p, name)].offsets.is_empty(), "{name}");
    }
    // A second method has a key adapter with the same typed projection.
    // Only exercise the planner on this synthetic key producer/consumer.
    let key = position(&p, "scalar");
    let row = Ty::Named("Row".into());
    let packet = Ty::Named("Packet".into());
    p.methods[key].code.extend([
        Step::Call(Call {
            op: Op::Variant("One".into()),
            args: vec![row.clone()],
            ret: packet.clone(),
        }),
        Step::Call(Call {
            op: Op::Field("1".into()),
            args: vec![packet],
            ret: row,
        }),
    ]);
    let mut spaces = Vec::new();
    spaces.resize_with(p.methods.len(), Space::default);
    Space::plan_records(&p, &mut spaces);
    assert!(!spaces[key].records.is_empty());
    assert!(spaces[read].offsets.is_empty());
}
