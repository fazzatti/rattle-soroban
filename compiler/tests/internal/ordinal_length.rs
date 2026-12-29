use super::*;

const CHECKED: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,contracttype,Address,Vec,Bytes,Env};
#[contracttype] #[derive(Clone, Eq, PartialEq)]
pub enum Mode { Open, Permit(Address), Halt }
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn active(mode:Mode)->bool { mode == Mode::Open }
    pub fn pair(a:Address,n:u32)->(Address,u32) { (a,n) }
    pub fn same(a:Address,b:Address)->bool { a == b }
    pub fn idle()->u32 { 3u32 }
}";

fn imports(wasm: &[u8]) -> BTreeSet<&'static str> {
    Module::new(&Engine::default(), wasm)
        .unwrap()
        .imports()
        .map(|i| {
            host::IMPORTS
                .iter()
                .find(|h| (h.1, h.2) == (i.module(), i.name()))
                .unwrap()
                .0
        })
        .collect()
}

#[test]
fn only_the_unique_scalar_shape_can_retire_the_length_import() {
    let mut p = program(include_str!("../../../examples/rwa/policy.rt"));
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let (bytes, _) = encode(&p).unwrap();
        let used = imports(&bytes);
        assert!(!used.contains("vec_len"));
        assert!(used.contains("symbol_index_in_linear_memory"));
        lift::decode(&mut p, &bytes).unwrap();
    }
    for source in [
        CHECKED.replace("Permit(Address)", "Permit(Address,Address)"),
        CHECKED.replace("Permit(Address)", "Permit(Address), Also(u32)"),
        CHECKED.replace("Permit(Address)", "Permit(Vec<u32>)"),
        CHECKED.replace("Permit(Address)", "Permit(Address), ExternalReference"),
        CHECKED.replace("Permit(Address)", "Permit"),
        CHECKED.replace("mode == Mode::Open", "true"),
        CHECKED.replace("a == b", "true"),
        CHECKED.replace(
            "impl C {",
            "impl C { pub fn more(m:Mode)->bool { m == Mode::Halt }",
        ),
        CHECKED.replace(
            "impl C {",
            "impl C { pub fn size(v:Vec<u32>)->u32 { v.len() }",
        ),
        CHECKED.replace(
            "impl C {",
            "impl C { pub fn raw(e:Env)->u64 { Bytes::new(&e).to_val().get_payload() }",
        ),
    ] {
        let p = program(&source);
        assert!(
            imports(&encode(&p).unwrap().0).contains("vec_len"),
            "{source}"
        );
    }
}

const PREFIX: i64 = (3 << 33) | 75;
const UNKNOWN: i64 = (4 << 33) | 74;

fn linker(engine: &Engine) -> Linker<Input> {
    let mut link = host_calls(engine);
    link.func_wrap(
        "v",
        "g",
        |mut c: Caller<'_, Input>, ptr: i64, count: i64| {
            let n = (count >> 32) as usize;
            let start = (ptr >> 32) as usize;
            assert_eq!((count, ptr), (u32val(n), u32val(start)));
            assert!(n <= 2);
            let memory = c.get_export("memory").unwrap().into_memory().unwrap();
            let values = memory.data(&c)[start..start + 8 * n]
                .chunks_exact(8)
                .map(|bytes| i64::from_le_bytes(bytes.try_into().unwrap()))
                .collect();
            c.data_mut().prefix = values;
            PREFIX
        },
    )
    .unwrap();
    link.func_wrap("x", "0", |mut c: Caller<'_, Input>, a: i64, b: i64| {
        assert_eq!((a, b), (VECTOR, PREFIX));
        let n = c.data().prefix.len();
        // No tail element, invalid tag or unchecked payload can enter a
        // comparison, including an arbitrarily nested vector.
        assert_eq!(c.data().prefix, c.data().values[..n]);
        if n == 2 {
            assert_eq!(c.data().prefix[1], ADDRESS);
        }
        c.data_mut().calls.push(["empty", "one", "two"][n]);
        i64::from(n != c.data().values.len())
    })
    .unwrap();
    link
}

#[test]
fn prefix_comparisons_keep_exact_traps_without_visiting_trailing_objects() {
    use wasmi::TrapCode;
    let engine = Engine::default();
    let linker = linker(&engine);
    let mut p = program(CHECKED);
    let original = p.methods.clone();
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        p.defs.optimization = goal;
        let (bytes, _) = encode(&p).unwrap();
        assert_eq!(
            imports(&bytes),
            BTreeSet::from([
                "vec_new_from_linear_memory",
                "vec_get",
                "obj_cmp",
                "symbol_index_in_linear_memory"
            ])
        );
        lift::decode(&mut p, &bytes).unwrap();
        for (m, before) in p.methods.iter().zip(&original) {
            assert_eq!(m.code, before.code);
        }
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut store = Store::new(&engine, Input::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let f = instance
            .get_typed_func::<i64, i64>(&store, "active")
            .unwrap();
        assert_eq!(
            f.call(&mut store, ADDRESS).unwrap_err().as_trap_code(),
            Some(TrapCode::UnreachableCodeReached)
        );
        assert!(store.data().calls.is_empty());
        let one = &["empty", "tag", "one"][..];
        let two = &["empty", "tag", "one", "payload", "two"][..];
        let missing = &["empty", "tag", "index"][..];
        let bad = &["empty", "tag", "one", "payload"][..];
        let open = small("Open");
        let permit = small("Permit");
        for (values, expected, trace) in [
            (vec![open], Some(1), one),
            (vec![small("Halt")], Some(0), one),
            (
                vec![BOXED_OPEN],
                Some(1),
                &["empty", "tag", "index", "one"][..],
            ),
            (vec![permit, ADDRESS], Some(0), two),
            (vec![], None, &["empty"][..]),
            (vec![ADDRESS], None, &["empty", "tag"][..]),
            (vec![small("Other")], None, missing),
            (vec![UNKNOWN], None, missing),
            (vec![BAD_ENCODING], None, missing),
            (vec![BAD_ORDINAL], None, missing),
            (vec![open, VECTOR], None, one),
            (vec![permit], None, one),
            (vec![permit, VECTOR], None, bad),
            (vec![permit, ADDRESS | 256], None, bad),
            (vec![permit, ADDRESS, VECTOR], None, two),
        ] {
            let unknown = values == [small("Other")] || values == [UNKNOWN];
            store.data_mut().values = values;
            store.data_mut().calls.clear();
            let result = f.call(&mut store, VECTOR);
            assert_eq!(store.data().calls, trace);
            match expected {
                Some(word) => assert_eq!(result.unwrap(), word),
                None if unknown => {
                    assert_eq!(result.unwrap_err().to_string(), "unknown case")
                }
                None => assert_eq!(
                    result.unwrap_err().as_trap_code(),
                    Some(TrapCode::UnreachableCodeReached)
                ),
            }
        }
    }
}
