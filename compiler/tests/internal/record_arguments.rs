use super::*;
use crate::OptimizationGoal;
use adapters::u32val;
use wasmi::{Caller, Engine, Linker, Module, Store};

#[path = "record_argument_unions.rs"]
mod unions;

const SOURCE: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, contracttype};
#[contracttype] pub struct Row { pub z: u32, pub a: u32 }
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn choose(left: Row, first: bool, right: Row) -> u32 {
        if first { left.a } else { right.a }
    }
    pub fn scalar(x: u32) -> u32 { x }
}";

const LEFT: i64 = 1 << 32 | 76;
const RIGHT: i64 = 3 << 32 | 76;
const MISSING: i64 = 5 << 32 | 76;
const MALFORMED: i64 = 7 << 32 | 76;

// Read the actual query table. An extra symbol may be ignored, but a
// missing required member becomes Void and must still fail its check.
fn unpack(mut caller: Caller<'_, Vec<i64>>, row: i64, keys: i64, out: i64, n: i64) -> i64 {
    caller.data_mut().push(row);
    assert_eq!((keys as u32, out as u32, n), (4, 4, u32val(2)));
    let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
    let table = (keys as u64 >> 32) as usize;
    let start = (out as u64 >> 32) as usize;
    assert_eq!(start % 8, 0);
    let z = match row {
        MISSING => None,
        MALFORMED => Some(5),
        _ => Some(u32val(66)),
    };
    let fields = [
        (b'a', Some(u32val(if row == LEFT { 22 } else { 33 }))),
        (b'm', Some(u32val(44))),
        (b'z', z),
    ];
    for (i, expected) in [b'a', b'z'].into_iter().enumerate() {
        let bytes = memory.data(&caller);
        let pos = table + 8 * i;
        let key = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        assert_eq!(&bytes[pos + 4..pos + 8], &1u32.to_le_bytes());
        assert_eq!(bytes[key], expected);
        let word = fields
            .iter()
            .find(|(k, _)| *k == bytes[key])
            .unwrap()
            .1
            .unwrap_or(2);
        memory
            .write(&mut caller, start + 8 * i, &word.to_le_bytes())
            .unwrap();
    }
    2
}

#[test]
fn checked_arguments_are_disjoint_and_trap_in_source_order_in_both_profiles() {
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let mut p = program(SOURCE);
        p.defs.optimization = goal;
        let id = position(&p, "choose");
        let original = p.methods[id].code.clone();
        let (wasm, layout) = encode(&p).unwrap();
        assert_eq!(map_imports(&wasm), BTreeSet::from(["c"]));
        let deferred = goal == OptimizationGoal::Memory;
        assert_eq!(
            matches!(
                layout.sites[id].first().unwrap().action,
                Action::Initialize(_)
            ),
            deferred
        );
        lift::decode(&mut p, &wasm).unwrap();
        assert_eq!(p.methods[id].code, original);

        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        linker.func_wrap("m", "c", unpack).unwrap();
        let mut store = Store::new(&engine, Vec::<i64>::new());
        let guest = linker.instantiate_and_start(&mut store, &module).unwrap();
        let memory = guest.get_memory(&store, "memory").unwrap();
        let scalar = guest.get_typed_func::<i64, i64>(&store, "scalar").unwrap();
        assert_eq!(scalar.call(&mut store, u32val(9)).unwrap(), u32val(9));
        assert_eq!(memory.data(&store).is_empty(), deferred);
        let choose = guest
            .get_typed_func::<(i64, i64, i64), i64>(&store, "choose")
            .unwrap();
        for (input, output, trace) in [
            ((LEFT, 1, RIGHT), Some(22), vec![LEFT, RIGHT]),
            ((LEFT, 0, RIGHT), Some(33), vec![LEFT, RIGHT]),
            ((LEFT | 256, 0, RIGHT), None, vec![]),
            ((MISSING, 0, RIGHT), None, vec![MISSING]),
            ((LEFT, 2, RIGHT), None, vec![LEFT]),
            ((LEFT, 1, MALFORMED), None, vec![LEFT, MALFORMED]),
        ] {
            store.data_mut().clear();
            assert_eq!(choose.call(&mut store, input).ok(), output.map(u32val));
            assert_eq!(store.data(), &trace);
        }
    }
}

#[test]
fn policy_snapshots_replay_without_rebuilding_or_rereading_maps() {
    let mut p = program(include_str!("../../../examples/rwa/policy.rt"));
    let spaces = plans(&p);
    for (name, n) in [("created", 1), ("destroyed", 1), ("transferred", 2)] {
        let space = &spaces[position(&p, name)];
        assert_eq!(space.offsets.len(), n, "{name}");
        assert!(space.offsets.iter().all(|(_, words)| *words == 3));
    }
    let original = p.methods.clone();
    let wasm = emit(&p).unwrap();
    assert_eq!(map_imports(&wasm), BTreeSet::from(["c"]));
    lift::decode(&mut p, &wasm).unwrap();
    for (m, before) in p.methods.iter().zip(original) {
        assert_eq!(m.code, before.code, "{}", m.name);
    }
}

#[test]
fn arguments_that_escape_or_need_conversion_keep_their_wire_representation() {
    let p = program(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract, contractimpl, contracttype, Env};
        #[contracttype] pub struct Row { pub a: u32 }
        #[contracttype] pub struct Maybe { pub a: u32, pub z: Option<u32> }
        fn read(row: Row) -> u32 { row.a }
        #[contract] pub struct C;
        #[contractimpl] impl C {
            pub fn echo(row: Row) -> Row { row }
            pub fn pass(row: Row) -> u32 { read(row) }
            pub fn spare(row: Maybe) -> u32 { row.a }
            pub fn save(env: Env, k: u32, row: Row) {
                env.storage().temporary().set(&k, &row);
            }
        }",
    );
    for space in plans(&p) {
        assert!(!space.records.iter().any(|c| c.op == Op::Check));
    }
}

#[test]
fn only_named_checks_emit_argument_decoders() {
    let p = program(SOURCE);
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body::new(&mut pool, &mut layout, &p.defs, 2);
    let row = Ty::Named("Row".into());
    for (op, ret) in [(Op::Check, Ty::U32), (Op::Pack(vec![]), row.clone())] {
        let call = Call {
            op,
            args: vec![ret.clone()],
            ret,
        };
        assert!(!body.unpack_argument(&call));
        assert!(body.code.ops.is_empty());
    }
    let check = Call {
        op: Op::Check,
        args: vec![row.clone()],
        ret: row,
    };
    assert!(body.unpack_argument(&check));
    assert!(matches!(body.code.ops.last(), Some(G(1))));
}

#[test]
fn only_the_original_checks_can_own_a_complete_private_argument_frame() {
    let mut p = program(SOURCE);
    let id = position(&p, "choose");
    let mut spaces = Space::plans(&p);
    // Enough room for the first argument only. Do not install half a plan.
    spaces[id].bytes = 65536 - 16;
    Space::plan_records(&p, &mut spaces);
    assert!(spaces[id].offsets.is_empty() && spaces[id].records.is_empty());
    let original = p.methods[id].code.clone();
    for extra in [
        Step::Invoke("choose".into()),
        Step::Block(vec![original[1].clone()]),
        Step::Call(Call {
            op: Op::Wire(Wire::Payload),
            args: vec![Ty::Val],
            ret: Ty::U64,
        }),
    ] {
        p.methods[id].code.push(extra);
        assert!(plans(&p)[id].records.is_empty());
        p.methods[id].code.pop();
    }
    p.methods[id].code.swap(0, 6);
    assert!(plans(&p)[id].records.is_empty());
}
