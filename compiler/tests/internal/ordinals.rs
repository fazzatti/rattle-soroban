use super::*;
use crate::OptimizationGoal;
use wasmi::{Caller, Engine, Linker, Module, Store};

#[path = "ordinal_length.rs"]
mod arity;

const SOURCE: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracttype,Address};
#[contracttype] #[derive(Clone, Eq, PartialEq)]
pub enum Mode { Open, Permit(Address), Halt }
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn active(mode:Mode)->bool { mode == Mode::Open }
    pub fn other(mode:Mode)->bool { Mode::Halt != mode }
    pub fn echo(mode:Mode)->Mode { mode }
    pub fn idle()->u32 { 3u32 }
}";

fn program(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn select(p: &Program) -> Vec<Space> {
    let mut spaces = Space::plans(p);
    Space::prepare_writebacks(p, &mut spaces);
    Space::plan_records(p, &mut spaces);
    Space::plan_packed(p, &mut spaces);
    spaces
}

#[test]
fn a_policy_comparison_only_consumes_the_checked_case_index() {
    let p = program(include_str!("../../../examples/rwa/policy.rt"));
    let spaces = select(&p);
    let i = p
        .methods
        .iter()
        .position(|m| m.name == "transferred")
        .unwrap();
    let calls = &spaces[i].packed;
    assert!(calls
        .iter()
        .any(|c| matches!(&c.op, Op::Variant(tag) if tag == "Recovery")));
    assert!(calls
        .iter()
        .any(|c| matches!(&c.op, Op::Check) && c.ret == Ty::Named("TransferKind".into())));
    assert!(calls
        .iter()
        .any(|c| matches!(&c.op, Op::Arithmetic(op) if op == "==")
            && c.args[0] == Ty::Named("TransferKind".into())));
}

#[test]
fn reject_payload_equality_aliases_competing_uses_and_malformed_prologues() {
    let mut p = program(&SOURCE.replace(
        "impl C {",
        r"impl C {
        pub fn compare(a:Mode,b:Mode)->bool { a == b }
        pub fn with_value(a:Mode,addr:Address)->bool { a == Mode::Permit(addr) }
        pub fn again(a:Mode,flag:bool)->bool {
            if flag { a == Mode::Open } else { Mode::Halt == Mode::Open }
        }
        pub fn unused(a:Mode)->bool { true }
        pub fn choose(a:Mode,flag:bool)->bool {
            if flag { a == Mode::Open } else { Mode::Halt != a }
        }
    ",
    ));
    for (m, space) in p.methods.iter().zip(select(&p)) {
        let packed = matches!(m.name.as_str(), "active" | "other" | "choose");
        assert_eq!(!space.packed.is_empty(), packed, "{}", m.name);
    }
    let i = p.methods.iter().position(|m| m.name == "active").unwrap();
    let method = &mut p.methods[i];
    let inner = method.code.split_off(3);
    method.code.push(Step::Block(inner));
    let mut spaces = Space::plans(&p);
    plan(&p, &mut spaces);
    assert_eq!(spaces[i].packed.len(), 3);
    spaces[i].packed.clear();
    spaces[i].observes_handles = true;
    plan(&p, &mut spaces);
    assert!(spaces[i].packed.is_empty());
    spaces[i].observes_handles = false;
    p.methods[i].code[0] = Step::Get(1);
    plan(&p, &mut spaces);
    assert!(spaces[i].packed.is_empty());
}

const VECTOR: i64 = 75;
const BOXED_OPEN: i64 = (1 << 33) | 74;
const ADDRESS: i64 = (2 << 33) | 77;
const BAD_ORDINAL: i64 = (5 << 33) | 74;
const BAD_ENCODING: i64 = (6 << 33) | 74;

#[derive(Default)]
struct Input {
    values: Vec<i64>,
    calls: Vec<&'static str>,
    prefix: Vec<i64>,
}

fn small(name: &str) -> i64 {
    Symbol::try_from_small_str(name)
        .unwrap()
        .to_val()
        .get_payload() as i64
}

fn host_calls(engine: &Engine) -> Linker<Input> {
    let mut linker = Linker::<Input>::new(engine);
    linker
        .func_wrap("v", "3", |mut c: Caller<'_, Input>, id: i64| {
            assert_eq!(id, VECTOR);
            c.data_mut().calls.push("len");
            u32val(c.data().values.len())
        })
        .unwrap();
    linker
        .func_wrap("v", "1", |mut c: Caller<'_, Input>, id: i64, at: i64| {
            assert_eq!(id, VECTOR);
            let i = (at >> 32) as usize;
            assert_eq!(at, u32val(i));
            c.data_mut().calls.push(["tag", "payload"][i]);
            c.data().values[i]
        })
        .unwrap();
    linker
        .func_wrap(
            "b",
            "m",
            |mut c: Caller<'_, Input>, tag: i64, ptr: i64, len: i64| {
                c.data_mut().calls.push("index");
                assert_eq!(len, u32val(3));
                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                let bytes = memory.data(&c);
                let labels = ["Halt", "Open", "Permit"];
                for (i, label) in labels.iter().enumerate() {
                    let p = (ptr >> 32) as usize + 8 * i;
                    let start = u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap()) as usize;
                    let n = u32::from_le_bytes(bytes[p + 4..p + 8].try_into().unwrap()) as usize;
                    assert_eq!(&bytes[start..start + n], label.as_bytes());
                }
                let name = match tag {
                    BOXED_OPEN => small("Open"),
                    BAD_ORDINAL => return Ok(u32val(3)),
                    BAD_ENCODING => return Ok(5i64),
                    _ => tag,
                };
                labels
                    .iter()
                    .position(|label| small(label) == name)
                    .map(u32val)
                    .ok_or_else(|| wasmi::Error::new("unknown case"))
            },
        )
        .unwrap();
    linker
}

#[test]
fn validate_before_comparing_and_keep_the_original_vector_for_escaping_methods() {
    let engine = Engine::default();
    let linker = host_calls(&engine);
    let mut p = program(SOURCE);
    let source = p.methods.clone();
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let (bytes, layout) = encode(&p).unwrap();
        // Only vec_len, vec_get and symbol_index are linked. The public
        // echo must keep a distinct check even though the types agree.
        assert_eq!(layout.imports, 3);
        lift::decode(&mut p, &bytes).unwrap();
        for (method, original) in p.methods.iter().zip(&source) {
            assert_eq!(method.code, original.code);
        }
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut store = Store::new(&engine, Input::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let idle = instance.get_typed_func::<(), i64>(&store, "idle").unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        assert_eq!(idle.call(&mut store, ()).unwrap(), u32val(3));
        if goal == OptimizationGoal::Memory {
            assert_eq!(memory.size(&store), 0);
        }
        let active = instance
            .get_typed_func::<i64, i64>(&store, "active")
            .unwrap();
        let other = instance
            .get_typed_func::<i64, i64>(&store, "other")
            .unwrap();
        let echo = instance.get_typed_func::<i64, i64>(&store, "echo").unwrap();
        assert!(active.call(&mut store, ADDRESS).is_err());
        assert!(store.data().calls.is_empty());
        let checked = &["len", "tag", "index"][..];
        let payload = &["len", "tag", "index", "payload"][..];
        for (values, yes, different, trace) in [
            (vec![small("Open")], Some(1), Some(1), checked),
            (vec![BOXED_OPEN], Some(1), Some(1), checked),
            (vec![small("Halt")], Some(0), Some(0), checked),
            (vec![small("Permit"), ADDRESS], Some(0), Some(1), payload),
            (vec![], None, None, &["len"][..]),
            (vec![ADDRESS], None, None, &["len", "tag"][..]),
            (vec![small("Other")], None, None, checked),
            (vec![small("Open"), ADDRESS], None, None, checked),
            (vec![small("Permit")], None, None, checked),
            (vec![small("Permit"), u32val(4)], None, None, payload),
        ] {
            store.data_mut().values = values;
            for (f, expected) in [
                (&active, yes),
                (&other, different),
                (&echo, yes.map(|_| VECTOR)),
            ] {
                store.data_mut().calls.clear();
                let actual = f.call(&mut store, VECTOR);
                if store.data().values == [small("Other")] {
                    assert_eq!(actual.as_ref().unwrap_err().to_string(), "unknown case");
                }
                assert_eq!(actual.ok(), expected);
                assert_eq!(store.data().calls, trace);
            }
        }
        assert_eq!(memory.size(&store), 1);
    }
}
