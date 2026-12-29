//! Observe the host request, opaque reply and exact traps in emitted
//! instructions. A same-arity checker for the wrong tag is a live mutant.
use super::*;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Vec};
#[contract]pub struct Views;
#[contractimpl]impl Views{
    pub fn read(xs:Vec<u32>,k:u32)->u32 reads {} {xs.get_unchecked(k)}
    pub fn signed(xs:Vec<i32>,k:u32)->i32 reads {} {xs.get_unchecked(k)}
    pub fn marker(value:i32)->i32 reads {} {value}
}"#;

fn module(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(bytes, &[("v", "1", 2)])
}

fn site(m: &Module<'_>, name: &str) -> (usize, usize) {
    let ops = body(m, m.exports[name]);
    let (id, offset) = unique(ops.windows(2).filter_map(|s| match s {
        [(Op::Call { function_index: 0 }, _), (Op::Call { function_index }, at)] => {
            Some((*function_index as usize, *at))
        }
        _ => None,
    }));
    assert_eq!(m.functions[id - m.imports.len()].0, 1);
    (id, offset)
}

fn valid(args: &[BV; 3]) -> Bool {
    Bool::and(&[
        args[0].extract(31, 0).eq(u32v(75)),
        args[1].extract(31, 0).eq(u32v(4)),
    ])
}

fn violation(m: &Module<'_>, name: &str, tag: u32, args: &[BV; 3], failed: &Bool) -> Bool {
    let enabled = valid(args);
    let response = &args[2];
    let (out, calls) = m.scripted(
        name,
        &args[..2],
        &[Reply {
            import: 0,
            word: response.clone(),
            trap: failed.clone(),
        }],
    );
    Bool::or(&[
        mismatch(&calls[0], &enabled, &args[..2]),
        inequivalence(
            out,
            Outcome {
                word: response.clone(),
                trap: Bool::or(&[
                    enabled.not(),
                    failed.clone(),
                    response.extract(31, 0).ne(u32v(tag)),
                ]),
            },
        ),
    ])
}

fn execute(bytes: &[u8], [xs, key, value]: [u64; 3]) -> Option<u64> {
    use wasmi::{Caller, Engine, Linker, Store};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            "v",
            "1",
            move |mut caller: Caller<'_, Option<(u64, u64)>>, v: i64, k: i64| {
                assert!(caller.data_mut().replace((v as u64, k as u64)).is_none());
                value as i64
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, None);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let f = instance
        .get_typed_func::<(i64, i64), i64>(&store, "read")
        .unwrap();
    let result = f.call(&mut store, (xs as i64, key as i64)).ok();
    assert_eq!(*store.data(), Some((xs, key)));
    result.map(|n| n as u64)
}

#[test]
fn imported_reads_share_the_correct_unary_checks_without_weakening_any_tag() {
    let bytes = artifact(SOURCE);
    let m = module(&bytes);
    let args = ["vector", "index", "host_word"].map(|n| BV::new_const(n, 64));
    let failed = Bool::new_const("host_trap");
    for (name, tag) in [("read", 4), ("signed", 5)] {
        unsat(name, violation(&m, name, tag, &args, &failed));
    }
    let (unsigned, at) = site(&m, "read");
    let (signed, _) = site(&m, "signed");
    let mutant = retarget(&bytes, at, 0x10, unsigned, signed);
    for tag in [4, 5] {
        let live = Bool::and(&[
            valid(&args),
            failed.not(),
            args[2].extract(31, 0).eq(u32v(tag)),
        ]);
        let sample = witness(
            violation(&module(&mutant), "read", 4, &args, &failed),
            live,
            &args,
        );
        assert_eq!(execute(&bytes, sample), (tag == 4).then_some(sample[2]));
        assert_eq!(execute(&mutant, sample), (tag == 5).then_some(sample[2]));
    }
}
