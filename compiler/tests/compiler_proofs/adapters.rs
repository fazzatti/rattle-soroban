//! Prove the visible effect of compact adapters, and check that each test
//! actually reached the intended machine shape. Use only the decoded Wasm.
use super::super::{artifact, inequivalence, ledger::mismatch, solver_for, unsat};
use super::{flag, u32v, word, Bool, Module, Op, Outcome, Reply, BV};
use z3::SatResult;

// Unsigned 32-bit operands are nonnegative as widened signed integers.
// With a positive divisor, truncation toward zero is floor. Every result
// fits 32 bits. Each caller specifies its own zero-divisor branch.
fn quotient(a: &BV, b: &BV) -> BV {
    a.zero_ext(32).bvsdiv(b.zero_ext(32)).extract(31, 0)
}

#[path = "adapters/aggregates.rs"]
mod aggregates;
#[path = "adapters/entry.rs"]
mod entry;
#[path = "adapters/exports.rs"]
mod exports;
#[path = "adapters/grouped_entry.rs"]
mod grouped_entry;
#[path = "adapters/host_checks.rs"]
mod host_checks;
#[path = "adapters/identities.rs"]
mod identities;
#[path = "adapters/leases.rs"]
mod leases;
#[path = "adapters/literals.rs"]
mod literals;
#[path = "adapters/locals.rs"]
mod locals;
#[path = "adapters/moves.rs"]
mod moves;
#[path = "adapters/predicates.rs"]
mod predicates;
#[path = "adapters/statements.rs"]
mod statements;
#[path = "adapters/vectors.rs"]
mod vectors;
#[path = "adapters/word.rs"]
mod word;

fn body<'a>(m: &Module<'a>, index: usize) -> Vec<(Op<'a>, usize)> {
    m.functions[index - m.imports.len()]
        .1
        .get_operators_reader()
        .unwrap()
        .into_iter_with_offsets()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn unique<T>(items: impl Iterator<Item = T>) -> T {
    let mut items = items;
    let first = items.next().expect("missing Wasm site");
    assert!(items.next().is_none(), "ambiguous Wasm site");
    first
}

// Only one-byte unsigned LEB indices may be exchanged in these kernels.
fn retarget(bytes: &[u8], at: usize, opcode: u8, from: usize, to: usize) -> Vec<u8> {
    assert!(from < 128 && to < 128 && from != to);
    assert_eq!(&bytes[at..at + 2], &[opcode, from as u8]);
    let mut changed = bytes.to_vec();
    changed[at + 1] = to as u8;
    changed
}

fn witness<const N: usize>(wrong: Bool, live: Bool, inputs: &[BV; N]) -> [u64; N] {
    let solver = solver_for(wrong);
    solver.assert(live);
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    std::array::from_fn(|i| model.eval(&inputs[i], true).unwrap().as_u64().unwrap())
}

fn replay(bytes: &[u8], name: &str, args: &[u64]) -> u64 {
    use wasmi::{Engine, Linker, Store, Val};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let args = args.iter().map(|&x| Val::I64(x as i64)).collect::<Vec<_>>();
    let mut out = [Val::I64(0)];
    instance
        .get_func(&store, name)
        .unwrap()
        .call(&mut store, &args, &mut out)
        .unwrap();
    out[0].i64().unwrap() as u64
}

// Both wrappers forward their argument at an SDK return boundary. This
// theorem is about guest words, before host interpretation of an Error.
#[test]
fn omitted_identities_preserve_the_selected_word_and_the_boolean_guard() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,Val,Error};
        #[contract] pub struct Choices;
        #[contractimpl] impl Choices {
            pub fn optional(first:bool,x:Val,y:Val)->Option<Val> reads {} {
                Some(if first { x } else { y })
            }
            pub fn accepted(first:bool,x:Val,y:Val)->Result<Val,Error> reads {} {
                Ok(if first { x } else { y })
            }
        }"#,
    );
    let m = Module::parse(&bytes);
    for i in 0..m.functions.len() {
        let ops = body(&m, i);
        assert!(
            !matches!(
                ops.as_slice(),
                [(Op::LocalGet { local_index: 0 }, _), (Op::End, _)]
            ),
            "retained a unary identity adapter"
        );
    }
    let args = ["first", "x", "y"].map(|id| BV::new_const(id, 64));
    let [first, x, y] = &args;
    for name in ["optional", "accepted"] {
        let wrong = |module: &Module<'_>| {
            inequivalence(
                module.run(name, &args),
                Outcome {
                    word: first.eq(word(1)).ite(x, y),
                    trap: first.bvugt(word(1)),
                },
            )
        };
        unsat(name, wrong(&m));
        // Exchange only the selected payload, after argument checks.
        let site = body(&m, m.exports[name])
            .into_iter()
            .rev()
            .find_map(|(op, at)| matches!(op, Op::LocalGet { local_index: 1 }).then_some(at))
            .unwrap();
        let changed = retarget(&bytes, site, 0x20, 1, 2);
        let valid = Bool::and(&[x.eq(word(2)), y.extract(31, 0).eq(u32v(3))]);
        let input = witness(wrong(&Module::parse(&changed)), valid, &args);
        assert_eq!(input[0], 1);
        assert_eq!(replay(&bytes, name, &input), 2);
        assert_eq!(replay(&changed, name, &input), input[2]);
    }
}

// Select the binary operation, independent of the unary entry validators.
fn binary(m: &Module<'_>, export: &str) -> (usize, usize) {
    unique(
        body(m, m.exports[export])
            .into_iter()
            .filter_map(|(op, at)| {
                let Op::Call { function_index } = op else {
                    return None;
                };
                let id = function_index as usize;
                (id >= m.imports.len() && m.functions[id - m.imports.len()].0 == 2)
                    .then_some((id, at))
            }),
    )
}

// A small module benefits from inlining. Introduce extra uses of the
// same three primitives in a separate method to exercise code sharing
// in a second artifact. Both modules have the same four public checks.
fn comparisons(shared: bool) -> Vec<u8> {
    let source = r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl};
        #[contract] pub struct Compare;
        #[contractimpl] impl Compare {
            pub fn same_i(x:i32,y:i32)->bool reads {} { x == y }
            pub fn same_u(x:u32,y:u32)->bool reads {} { x == y }
            pub fn less_i(x:i32,y:i32)->bool reads {} { x < y }
            pub fn less_u(x:u32,y:u32)->bool reads {} { x < y }
        }"#;
    if shared {
        let checks = "let _ = a == b; let _ = a < b; let _ = c < d;".repeat(14);
        let extra = format!("pub fn many(a:i32,b:i32,c:u32,d:u32) reads {{}} {{ {checks} }}");
        artifact(&source.replace("pub fn same_i", &format!("{extra} pub fn same_i")))
    } else {
        artifact(source)
    }
}

#[test]
fn signed_and_unsigned_words_share_equality_but_keep_distinct_orderings() {
    compare_and_mutate(true);
}

#[test]
fn signed_and_unsigned_inline_orderings_have_their_own_counterexample() {
    compare_and_mutate(false);
}

fn compare_and_mutate(shared: bool) {
    let bytes = comparisons(shared);
    let m = Module::parse(&bytes);
    let args = ["x", "y"].map(|id| BV::new_const(id, 64));
    let [a, b] = args.each_ref().map(|x| x.extract(63, 32));
    let valid = |tag| Bool::and(&args.each_ref().map(|arg| arg.extract(31, 0).eq(u32v(tag))));
    let wrong = |module: &Module<'_>, name: &str, tag, test| {
        inequivalence(
            module.run(name, &args),
            Outcome {
                word: flag(test, 64),
                trap: valid(tag).not(),
            },
        )
    };
    for (name, tag, test) in [
        ("same_i", 5, a.eq(&b)),
        ("same_u", 4, a.eq(&b)),
        ("less_i", 5, a.bvslt(&b)),
        ("less_u", 4, a.bvult(&b)),
    ] {
        unsat(name, wrong(&m, name, tag, test));
    }
    let changed = if shared {
        let (eq, _) = binary(&m, "same_i");
        assert_eq!(binary(&m, "same_u").0, eq);
        let (signed, site) = binary(&m, "less_i");
        let (unsigned, _) = binary(&m, "less_u");
        assert_ne!(signed, unsigned);
        assert!(eq != signed && eq != unsigned);
        retarget(&bytes, site, 0x10, signed, unsigned)
    } else {
        let comparison = |name: &str| {
            unique(
                body(&m, m.exports[name])
                    .into_iter()
                    .filter_map(|(op, at)| {
                        matches!(op, Op::I64Eq | Op::I64LtS | Op::I64LtU).then_some(at)
                    }),
            )
        };
        assert_eq!(bytes[comparison("same_i")], 0x51);
        assert_eq!(bytes[comparison("same_u")], 0x51);
        let site = comparison("less_i");
        assert_eq!(bytes[site], 0x53);
        assert_eq!(bytes[comparison("less_u")], 0x54);
        let mut changed = bytes.clone();
        changed[site] = 0x54;
        changed
    };
    let bad = wrong(&Module::parse(&changed), "less_i", 5, a.bvslt(&b));
    let input = witness(bad, valid(5), &args);
    let [x, y] = input.map(|raw| (raw >> 32) as u32);
    assert_ne!((x as i32) < (y as i32), x < y);
    assert_eq!(
        replay(&bytes, "less_i", &input),
        u64::from((x as i32) < (y as i32))
    );
    assert_eq!(replay(&changed, "less_i", &input), u64::from(x < y));
}
