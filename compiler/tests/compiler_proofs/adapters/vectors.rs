//! Distinct typed tuple packers may forward to one physical vector helper.
//! The observed scratch words, including their positions, remain distinct.
use super::*;
use z3::ast::Ast;

const SOURCE: &str = r#"#![dialect(Rust)]
    #![soroban]
    use soroban_sdk::{contract,contractimpl,Val};
    #[contract] pub struct Pairs;
    #[contractimpl] impl Pairs {
        pub fn left(raw:Val, n:u32)->(Val,u32) reads {} { (raw,n) }
        pub fn right(raw:Val, n:u32)->(u32,Val) reads {} { (n,raw) }
    }"#;
const IMPORTS: [(&str, &str, usize); 1] = [("v", "g", 2)];
const TWO: u64 = (2 << 32) | 4;

fn violation(module: &Module<'_>, name: &str, args: &[BV; 2], handle: &BV, fail: &Bool) -> Bool {
    let valid = args[1].extract(31, 0).eq(u32v(4));
    let reply = Reply {
        import: 0,
        word: handle.clone(),
        trap: fail.clone(),
    };
    let (out, trace) = module.scripted(name, args, &[reply]);
    let call = &trace[0];
    let base = call.args[0].simplify().as_u64().unwrap() >> 32;
    assert_eq!(base % 8, 0);
    assert!(base + 16 <= 65_536);
    let [a, b] = if name == "left" { [0, 1] } else { [1, 0] };
    Bool::or(&[
        mismatch(call, &valid, &[word((base << 32) | 4), word(TWO)]),
        Bool::and(&[
            valid.clone(),
            Bool::or(&[
                call.word_at(base).ne(&args[a]),
                call.word_at(base + 8).ne(&args[b]),
            ]),
        ]),
        inequivalence(
            out,
            Outcome {
                word: handle.clone(),
                trap: Bool::or(&[valid.not(), fail.clone()]),
            },
        ),
    ])
}

fn packed(bytes: &[u8], name: &str, inputs: [u64; 2]) -> [u64; 2] {
    use wasmi::{Caller, Engine, Linker, Store};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            "v",
            "g",
            |mut caller: Caller<'_, Option<[u64; 2]>>, ptr: i64, count: i64| {
                assert_eq!((ptr as u32, count as u64), (4, TWO));
                let mut buffer = [0u8; 16];
                caller
                    .get_export("memory")
                    .unwrap()
                    .into_memory()
                    .unwrap()
                    .read(&caller, (ptr as u64 >> 32) as usize, &mut buffer)
                    .unwrap();
                let values = std::array::from_fn(|i| {
                    u64::from_le_bytes(buffer[i * 8..i * 8 + 8].try_into().unwrap())
                });
                assert!(caller.data_mut().replace(values).is_none());
                75i64
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, None);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, name)
        .unwrap();
    assert_eq!(
        run.call(&mut store, inputs.map(|n| n as i64).into())
            .unwrap(),
        75
    );
    store.data_mut().take().unwrap()
}

#[test]
fn direct_calls_to_the_shared_packer_retain_both_scratch_words_in_order() {
    let bytes = artifact(SOURCE);
    let m = Module::with_imports(&bytes, &IMPORTS);
    let (packer, _) = binary(&m, "left");
    assert_eq!(binary(&m, "right").0, packer);
    let ops = body(&m, packer);
    assert_eq!(
        ops.iter()
            .filter(|(op, _)| matches!(op, Op::I64Store { .. }))
            .count(),
        2
    );
    assert!(ops
        .iter()
        .any(|(op, _)| matches!(op, Op::Call { function_index: 0 })));
    let args = ["raw", "tagged"].map(|name| BV::new_const(name, 64));
    let handle = BV::new_const("returned_handle", 32).concat(u32v(75));
    let fail = Bool::new_const("allocation_failed");
    let site = unique(
        ops.into_iter()
            .filter_map(|(op, at)| matches!(op, Op::LocalGet { local_index: 1 }).then_some(at)),
    );
    // Keep the call and its return word intact. Only the second memory
    // word changes. The mutation in one shared body affects both exports.
    let changed = retarget(&bytes, site, 0x20, 1, 0);
    let bad = Module::with_imports(&changed, &IMPORTS);
    for name in ["left", "right"] {
        unsat(name, violation(&m, name, &args, &handle, &fail));
        let live = Bool::and(&[
            fail.not(),
            args[0].eq(word(2)),
            args[1].extract(31, 0).eq(u32v(4)),
        ]);
        let input = witness(violation(&bad, name, &args, &handle, &fail), live, &args);
        let mut expected = input;
        if name == "right" {
            expected.reverse();
        }
        assert_eq!(packed(&bytes, name, input), expected);
        assert_eq!(packed(&changed, name, input), [expected[0]; 2]);
    }
}
