//! Search for a disagreement over arbitrary 64-bit Wasm argument words,
//! including malformed encodings. A correct kernel must have no witness.
//! Negative controls require a distinguishing input for the changed code.
//! These proofs decode the compiler's actual artifact, including adapters.
//! They do not invoke the ordinary contract verifier or trust its lifting.
#[path = "compiler_proofs/arrays.rs"]
mod arrays;
#[path = "compiler_proofs/borrows.rs"]
mod borrows;
#[path = "compiler_proofs/boundaries.rs"]
mod boundaries;
#[path = "compiler_proofs/clients.rs"]
mod clients;
#[path = "compiler_proofs/contract_error.rs"]
mod contract_error;
#[path = "compiler_proofs/control.rs"]
mod control;
#[path = "compiler_proofs/counters.rs"]
mod counters;
#[path = "compiler_proofs/dynamic_error.rs"]
mod dynamic_error;
#[path = "compiler_proofs/error.rs"]
mod error;
#[path = "compiler_proofs/events.rs"]
mod events;
#[path = "compiler_proofs/frames.rs"]
mod frames;
#[path = "compiler_proofs/host_abi.rs"]
mod host_abi;
#[path = "compiler_proofs/lazy_reads.rs"]
mod lazy_reads;
#[path = "compiler_proofs/ledger.rs"]
mod ledger;
#[path = "compiler_proofs/linear.rs"]
mod linear;
#[path = "compiler_proofs/narrow.rs"]
mod narrow;
#[path = "compiler_proofs/ordering.rs"]
mod ordering;
#[path = "compiler_proofs/pace.rs"]
mod pace;
#[path = "compiler_proofs/private_values.rs"]
mod private_values;
#[path = "compiler_proofs/protocol.rs"]
mod protocol;
#[path = "compiler_proofs/range_sum.rs"]
mod range_sum;
#[path = "compiler_proofs/record_views.rs"]
mod record_views;
#[path = "compiler_proofs/sdk_order.rs"]
mod sdk_order;
#[path = "compiler_proofs/search.rs"]
mod search;
#[path = "compiler_proofs/sentinels.rs"]
mod sentinels;
#[path = "compiler_proofs/specialization.rs"]
mod specialization;
#[path = "compiler_proofs/ttl.rs"]
mod ttl;
#[path = "compiler_proofs/typed_reply.rs"]
mod typed_reply;
#[path = "compiler_proofs/typed_tuple.rs"]
mod typed_tuple;
#[path = "compiler_proofs/user_values.rs"]
mod user_values;
#[path = "compiler_proofs/verification.rs"]
mod verification;
#[path = "compiler_proofs/wasm.rs"]
mod wasm;
#[path = "compiler_proofs/wide.rs"]
mod wide;
#[path = "compiler_proofs/words.rs"]
mod words;

use rattle_soroban::compile_unverified;
use wasm::{flag, Module, Outcome};
use z3::{
    ast::{Bool, BV},
    Params, SatResult, Solver,
};

fn word(n: u64) -> BV {
    BV::from_u64(n, 64)
}
fn u32v(n: u32) -> BV {
    BV::from_u64(n.into(), 32)
}

fn compile(args: &str, output: &str, expression: &str) -> Vec<u8> {
    let source = format!(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub struct Kernel;
#[contractimpl]
impl Kernel {{
    pub fn run({args}) -> {output} reads {{}} {{ {expression} }}
}}"#
    );
    artifact(&source)
}

fn artifact(source: &str) -> Vec<u8> {
    let module = rattle_soroban::compile(source, true).unwrap_or_else(|e| panic!("{source}\n{e}"));
    assert_eq!(module.wasm, compile_unverified(source).unwrap().wasm);
    module.wasm
}

fn memory_artifact(source: &str) -> Vec<u8> {
    let build = |verify| {
        rattle_soroban::compile_for(source, verify, rattle_soroban::OptimizationGoal::Memory)
            .unwrap()
            .wasm
    };
    let bytes = build(true);
    assert_eq!(bytes, build(false));
    bytes
}

// Pin the complete import table shared by proofs of the paired extensions guest.
fn extensions_module(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(
        bytes,
        &[
            ("x", "5", 1), // 0: fail_with_error
            ("m", "0", 3),
            ("b", "3", 2), // 2: bytes_new_from_linear_memory
            ("b", "f", 3),
            ("v", "1", 2),
            ("b", "1", 4), // 5: bytes_copy_to_linear_memory
            ("b", "8", 1), // 6: bytes_len
            ("b", "o", 1),
            ("b", "0", 1),
            ("v", "3", 1),
            ("b", "j", 2), // 10: symbol_new_from_linear_memory
            ("m", "b", 3),
            ("x", "1", 2),
            ("p", "_", 1),
            ("i", "_", 1),
            ("p", "1", 2),
            ("p", "0", 1),
            ("p", "2", 1),
            ("d", "0", 3),
            ("x", "0", 2),
            ("v", "5", 1),
            ("m", "4", 2),
            ("m", "1", 2),
            ("b", "_", 1),
            ("v", "h", 3),
            ("d", "_", 3),
            ("v", "g", 2), // 26: vec_new_from_linear_memory
            ("i", "0", 1),
        ],
    )
}

fn solver_for(counterexample: Bool) -> Solver {
    make_solver(counterexample, false)
}

// Explicitly reduce nested reads over symbolic writes before bit-vector
// reasoning. Neither argument tags nor index words are constrained.
fn memory_solver_for(counterexample: Bool) -> Solver {
    make_solver(counterexample, true)
}

fn make_solver(counterexample: Bool, expand_memory: bool) -> Solver {
    let solver = Solver::new();
    let mut params = Params::new();
    params.set_u32("timeout", 30_000);
    params.set_bool("blast_select_store", expand_memory);
    solver.set_params(&params).unwrap();
    solver.assert(counterexample);
    solver
}

fn inequivalence(actual: Outcome, expected: Outcome) -> Bool {
    Bool::or(&[
        actual.trap.xor(&expected.trap),
        Bool::and(&[expected.trap.not(), actual.word.ne(&expected.word)]),
    ])
}

fn prove(label: &str, bytes: &[u8], args: &[BV], expected: Outcome) {
    unsat(
        label,
        inequivalence(Module::parse(bytes).run("run", args), expected),
    );
}

fn unsat(label: &str, counterexample: Bool) {
    require_unsat(label, solver_for(counterexample));
}

// Closed bit-vector goals with several dependent arithmetic operations
// can spend most of the general solver's budget in word-level rewrites.
// Reduce the whole query to propositional gates before looking for a model.
fn bitvector_unsat(label: &str, counterexample: Bool) {
    use z3::Tactic;
    let solver = Tactic::new("simplify")
        .and_then(&Tactic::new("bit-blast"))
        .and_then(&Tactic::new("sat"))
        .solver();
    let mut params = Params::new();
    params.set_u32("timeout", 30_000);
    solver.set_params(&params).unwrap();
    solver.assert(counterexample);
    require_unsat(label, solver);
}

fn require_unsat(label: &str, solver: Solver) {
    match solver.check() {
        SatResult::Unsat => println!("UNSAT {label}"),
        SatResult::Unknown => panic!("{label} inconclusive: {:?}", solver.get_reason_unknown()),
        SatResult::Sat => panic!("{label} counterexample: {}", solver.get_model().unwrap()),
    }
}

fn total(value: BV) -> Outcome {
    Outcome {
        word: value,
        trap: Bool::from_bool(false),
    }
}

#[test]
fn protocol_30_val_observers_on_every_payload() {
    let x = BV::new_const("x", 64);
    let tag = x.extract(7, 0);
    let is = |n| tag.eq(BV::from_u64(n, 8));
    let range = |lo, hi| Bool::or(&(lo..=hi).map(is).collect::<Vec<_>>());
    let object = range(64, 79);
    let major = x.extract(63, 32);
    let minor = x.extract(31, 8);
    let empty = minor.eq(BV::from_u64(0, 24));
    let defined = Bool::or(&[range(0, 14), object.clone()]);
    let code = defined.ite(&tag, &BV::from_u64(127, 8));
    let good_error = Bool::or(&[
        empty.clone(),
        Bool::and(&[minor.bvule(BV::from_u64(9, 24)), major.bvule(u32v(9))]),
    ]);
    let valid = Bool::or(&[
        Bool::and(&[range(0, 2), x.extract(63, 8).eq(BV::from_u64(0, 56))]),
        Bool::and(&[is(3), good_error]),
        Bool::and(&[Bool::or(&[is(4), is(5), object.clone()]), empty]),
        range(6, 13),
        Bool::and(&[is(14), x.extract(63, 62).eq(BV::from_u64(0, 2))]),
    ]);
    for (expression, expected) in [
        ("a.is_object()", object),
        ("a.is_good()", valid),
        ("a.is_void()", x.eq(word(2))),
        ("a.is_false()", x.eq(word(0))),
        ("a.is_true()", x.eq(word(1))),
    ] {
        prove(
            expression,
            &compile("a: Val", "bool", expression),
            std::slice::from_ref(&x),
            total(flag(expected, 64)),
        );
    }
    prove(
        "tag",
        &compile("a: Val", "u32", "a.get_tag() as u32"),
        std::slice::from_ref(&x),
        total(code.zero_ext(24).concat(u32v(4))),
    );
    let y = BV::new_const("y", 64);
    prove(
        "shallow equality",
        &compile("a: Val, b: Val", "bool", "a.shallow_eq(&b)"),
        &[x.clone(), y.clone()],
        total(flag(x.eq(&y), 64)),
    );
}

#[test]
fn typed_abi_and_narrowing_casts() {
    let x = BV::new_const("input", 64);
    let tag = x.extract(31, 0);
    for (src, from) in [("i32", 5), ("u32", 4)] {
        for (dst, to) in [("i32", 5), ("u32", 4)] {
            let expr = format!("a as {dst}");
            prove(
                &format!("{src} -> {dst}"),
                &compile(&format!("a: {src}"), dst, &expr),
                std::slice::from_ref(&x),
                Outcome {
                    word: x.extract(63, 32).concat(u32v(to)),
                    trap: tag.ne(u32v(from)),
                },
            );
        }
    }
    prove(
        "bool input",
        &compile("a: bool", "bool", "a"),
        std::slice::from_ref(&x),
        Outcome {
            word: x.clone(),
            trap: Bool::and(&[x.ne(word(0)), x.ne(word(1))]),
        },
    );
}

fn unpack(word: &BV, signed: bool) -> BV {
    let count = BV::from_u64(32, 64);
    if signed {
        word.bvashr(&count)
    } else {
        word.bvlshr(&count)
    }
}

fn fits_word(wide: &BV, signed: bool) -> Bool {
    if signed {
        wide.extract(31, 0).sign_ext(32).eq(wide)
    } else {
        wide.bvule(word(u32::MAX.into()))
    }
}

// Factor the range proof out of the nonlinear product. This lemma is
// universal over every possible intermediate, including wrapped underflow.
#[test]
fn narrowing_agrees_with_the_integer_bounds() {
    let n = BV::new_const("n", 64);
    let signed = Bool::and(&[
        n.bvsge(BV::from_i64(i32::MIN.into(), 64)),
        n.bvsle(BV::from_i64(i32::MAX.into(), 64)),
    ]);
    let unsigned = n.extract(63, 32).eq(u32v(0));
    for (sign, range) in [(true, signed), (false, unsigned)] {
        let high = n.extract(63, 32);
        let reference = if sign {
            high.sign_ext(32)
        } else {
            high.zero_ext(32)
        };
        unsat(
            &format!("ABI narrowing signed={sign}"),
            Bool::or(&[
                fits_word(&n, sign).xor(&range),
                unpack(&n, sign).ne(&reference),
            ]),
        );
    }
}

#[derive(Debug, Copy, Clone)]
enum Mode {
    Strict,
    Checked,
    Wrapping,
}

fn arithmetic(signed: bool, op: &str, mode: Mode, x: &BV, y: &BV) -> Outcome {
    let tag = if signed { 5 } else { 4 };
    let shift = matches!(op, "shl" | "shr");
    let bad_input = Bool::or(&[
        x.extract(31, 0).ne(u32v(tag)),
        y.extract(31, 0).ne(u32v(if shift { 4 } else { tag })),
    ]);
    let a = x.extract(63, 32);
    let b = y.extract(63, 32);
    let left = unpack(x, signed);
    let right = unpack(y, signed);
    let (low, overflow) = match op {
        "add" | "sub" | "mul" => {
            // A full product of two signed or unsigned words fits in
            // 64 bits. Check whether that value fits the Rust result type.
            let full = match op {
                "add" => left.bvadd(&right),
                "sub" => left.bvsub(&right),
                _ => left.bvmul(&right),
            };
            let low = full.extract(31, 0);
            let fits = fits_word(&full, signed);
            (low, fits.not())
        }
        "div" | "rem" => {
            let error = Bool::or(&[
                b.eq(u32v(0)),
                Bool::and(&[
                    Bool::from_bool(signed),
                    a.eq(u32v(1 << 31)),
                    b.eq(u32v(u32::MAX)),
                ]),
            ]);
            // Both unsigned 32-bit operands also fit positive signed i64.
            let result = if op == "div" {
                left.bvsdiv(&right)
            } else {
                left.bvsrem(&right)
            };
            (result.extract(31, 0), error)
        }
        "shl" | "shr" => {
            let n = b.extract(4, 0).zero_ext(27);
            let result = if op == "shl" {
                a.bvshl(&n)
            } else if signed {
                a.bvashr(&n)
            } else {
                a.bvlshr(&n)
            };
            (result, b.bvuge(u32v(32)))
        }
        _ => unreachable!(),
    };
    let encoded = low.concat(u32v(tag));
    match mode {
        Mode::Strict => Outcome {
            word: encoded,
            trap: Bool::or(&[bad_input, overflow]),
        },
        Mode::Checked => Outcome {
            word: overflow.ite(&word(2), &encoded),
            trap: bad_input,
        },
        Mode::Wrapping => Outcome {
            word: encoded,
            trap: if matches!(op, "div" | "rem") {
                Bool::or(&[bad_input, b.eq(u32v(0))])
            } else {
                bad_input
            },
        },
    }
}

#[test]
fn arithmetic_traps_options_and_wrapping_on_all_word_pairs() {
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    for (signed, ty) in [(true, "i32"), (false, "u32")] {
        for (name, op) in [
            ("add", "+"),
            ("sub", "-"),
            ("mul", "*"),
            ("div", "/"),
            ("rem", "%"),
            ("shl", "<<"),
            ("shr", ">>"),
        ] {
            let rhs = if matches!(name, "shl" | "shr") {
                "u32"
            } else {
                ty
            };
            let args = format!("a: {ty}, b: {rhs}");
            for mode in [Mode::Strict, Mode::Checked, Mode::Wrapping] {
                let (expression, ret) = match mode {
                    Mode::Strict => (format!("a {op} b"), ty.to_owned()),
                    Mode::Checked => (format!("a.checked_{name}(b)"), format!("Option<{ty}>")),
                    Mode::Wrapping => (format!("a.wrapping_{name}(b)"), ty.to_owned()),
                };
                let wasm = compile(&args, &ret, &expression);
                prove(
                    &format!("{ty} {name} {mode:?}"),
                    &wasm,
                    &[x.clone(), y.clone()],
                    arithmetic(signed, name, mode, &x, &y),
                );
            }
        }
    }
}

#[test]
fn changing_a_real_add_instruction_yields_a_replayable_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let mut wasm = compile("a: u32,b: u32", "u32", "a+b");
    let mut offsets = vec![];
    for payload in Parser::new(0).parse_all(&wasm) {
        if let Payload::CodeSectionEntry(f) = payload.unwrap() {
            for item in f.get_operators_reader().unwrap().into_iter_with_offsets() {
                if let (Operator::I64Add, offset) = item.unwrap() {
                    offsets.push(offset);
                }
            }
        }
    }
    assert_eq!(offsets.len(), 1);
    assert_eq!(wasm[offsets[0]], 0x7c);
    wasm[offsets[0]] = 0x7d; // i64.sub
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let actual = Module::parse(&wasm).run("run", &[x.clone(), y.clone()]);
    let expected = arithmetic(false, "add", Mode::Strict, &x, &y);
    let solver = solver_for(inequivalence(actual, expected));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let get = |v: &BV| model.eval(v, true).unwrap().as_u64().unwrap();
    let (x, y) = (get(&x), get(&y));
    assert_eq!((x as u32, y as u32), (4, 4));
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &wasm[..]).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, "run")
        .unwrap();
    let observed = run.call(&mut store, (x as i64, y as i64)).ok();
    let exact = ((x >> 32) as u32)
        .checked_add((y >> 32) as u32)
        .map(|n| (i64::from(n) << 32) | 4);
    assert_ne!(observed, exact);
}
