//! Connect an unbounded source range to the emitted, loop-free u32 kernel.
//! Use an independent mathematical recurrence and the raw Wasm evaluator.
use super::*;
use wasmparser::{Operator, Parser, Payload};
use z3::ast::Int;

const DIRECT: &str = r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub fn reduce(bound: u32) -> u32 {
    let mut total = 0u32;
    for value in 0..bound { total += value; }
    total
}
"#;

const FUSED: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, Env};
extern crate alloc;

#[contract]
pub struct AllocContract;

#[contractimpl]
impl AllocContract {
    /// Allocates a temporary vector holding values (0..count), then computes and returns their sum.
    pub fn sum(_env: Env, count: u32) -> u32 {
        let mut v1 = alloc::vec![];
        (0..count).for_each(|i| v1.push(i));
        let mut sum = 0;
        for i in v1 {
            sum += i;
        }
        sum
    }
}
"#;

const CASES: [(&str, &str); 2] = [("reduce", DIRECT), ("sum", FUSED)];

fn kernel(source: &str) -> Vec<u8> {
    // Keep the typed verifier and its proof-only reductions out of the test.
    compile_unverified(source).unwrap().wasm
}

#[test]
fn the_exact_prefix_sum_has_the_same_first_overflow_as_checked_addition() {
    let n = Int::new_const("count");
    let k = Int::new_const("prefix");
    let max = Int::from(u32::MAX);
    let input = Bool::and(&[n.ge(0), n.le(&max)]);
    let twice = |i: &Int| i * i - i;
    let square = &n * &n;
    // On the entire input domain both the square and the doubled sum are
    // exact in 64 unsigned bits. This also covers n = 0 and n = u32::MAX.
    unsat(
        "range sum base and exact width",
        Bool::and(&[
            input.clone(),
            Bool::or(&[
                twice(&Int::from(0)).ne(0),
                square.gt(Int::from(u64::MAX)),
                square.lt(&n),
            ]),
        ]),
    );
    // If s is the source accumulator after k iterations, 2*s = k*k-k.
    // Prove this by induction without a division or a parity hypothesis.
    // No checked prefix can overflow before the final sum exceeds MAX.
    let s = Int::new_const("accumulator");
    let next = &k + 1;
    let accumulated = (&s + &k) * 2;
    unsat(
        "range sum recurrence and monotone checked prefixes",
        Bool::and(&[
            input.clone(),
            k.ge(0),
            k.lt(&n),
            (&s * 2).eq(twice(&k)),
            Bool::or(&[
                s.lt(0),
                accumulated.ne(twice(&next)),
                accumulated.gt(twice(&n)),
                next.gt(&max),
            ]),
        ]),
    );
    unsat(
        "range sum first overflow",
        Bool::and(&[input, twice(&n).gt(&max * 2).xor(n.gt(92_682))]),
    );
}

// Check the defining equation for the returned payload and the upper
// bits of the doubled sum independently of the guest's shifts and trap.
fn differs(bytes: &[u8], export: &str, input: &BV) -> Bool {
    let actual = Module::parse(bytes).run(export, std::slice::from_ref(input));
    let n = input.extract(63, 32).zero_ext(32);
    let twice = n.bvmul(&n).bvsub(&n);
    let invalid = input.extract(31, 0).ne(u32v(4));
    let overflow = twice.bvugt(word(u64::from(u32::MAX) * 2));
    let trap = Bool::or(&[invalid, overflow]);
    let payload = actual.word.extract(63, 32).zero_ext(32);
    let wrong = Bool::or(&[
        actual.word.extract(31, 0).ne(u32v(4)),
        payload.bvadd(&payload).ne(&twice),
    ]);
    Bool::or(&[actual.trap.xor(&trap), Bool::and(&[trap.not(), wrong])])
}

#[test]
fn both_range_shapes_check_the_complete_input_word_and_exact_sum() {
    let input = BV::new_const("soroban_val", 64);
    for (name, source) in CASES {
        unsat(
            &format!("range sum {name} on every Val"),
            differs(&kernel(source), name, &input),
        );
    }
}

fn guest(bytes: &[u8], name: &str) -> impl FnMut(u64) -> Option<u64> {
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let call = instance.get_typed_func::<i64, i64>(&store, name).unwrap();
    move |raw| {
        call.call(&mut store, raw as i64)
            .ok()
            .map(|word| word as u64)
    }
}

fn tagged(value: u32) -> u64 {
    (u64::from(value) << 32) | 4
}

fn checked(count: u32) -> Option<u64> {
    (0..count).try_fold(0u32, u32::checked_add).map(tagged)
}

#[test]
fn wasmi_observes_the_overflow_boundary_and_rejects_dirty_tags() {
    for (name, source) in CASES {
        let mut call = guest(&kernel(source), name);
        for n in [0, 1, 2, 65_536, 92_681, 92_682, 92_683, u32::MAX] {
            assert_eq!(call(tagged(n)), checked(n), "{name}({n})");
        }
        for tag in [0u32, 2, 3, 5, 0x104, 0x8000_0004, u32::MAX] {
            assert_eq!(call((2u64 << 32) | u64::from(tag)), None, "{name}: {tag}");
        }
    }
}

#[test]
fn an_inclusive_sum_mutant_has_a_replayable_counterexample() {
    let bytes = kernel(FUSED);
    let mut changed = bytes.clone();
    let mut offsets = vec![];
    for entry in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = entry.unwrap() {
            for item in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I64Sub, offset) = item.unwrap() {
                    offsets.push(offset);
                }
            }
        }
    }
    assert_eq!(offsets.len(), 1);
    assert_eq!(changed[offsets[0]], 0x7d);
    changed[offsets[0]] = 0x7c; // i64.add, including count in the sum
                                // Ask for a small, replayable difference between two successful
                                // calls. Only the negative control narrows the candidate inputs.
    let raw = BV::new_const("mutant_count", 12)
        .zero_ext(20)
        .concat(u32v(4));
    let solver = solver_for(differs(&changed, "sum", &raw));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = model.eval(&raw, true).unwrap().as_u64().unwrap();
    assert_eq!(input as u32, 4);
    let n = (input >> 32) as u32;
    let expected = checked(n).unwrap();
    assert_eq!(guest(&bytes, "sum")(input), Some(expected));
    let inclusive = guest(&changed, "sum")(input).unwrap();
    assert_ne!(inclusive, expected);
    assert_eq!(checked(n + 1), Some(inclusive));
    println!("SAT range sum mutation replayed at n={n}");
}
