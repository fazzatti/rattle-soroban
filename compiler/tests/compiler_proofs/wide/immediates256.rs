//! Compare emitted SDK arithmetic against exact payloads and a single
//! arbitrary host response. The oracle uses sign/zero extension identities,
//! not the generated biased-range tests. A miss must preserve both operands.
use super::*;

fn format(signed: bool) -> Format {
    Format {
        ty: if signed { "I256" } else { "U256" },
        width: 256,
        signed,
        small: if signed { 13 } else { 12 },
        object: if signed { 71 } else { 70 },
        imports: &[],
    }
}

fn kernel(f: Format, method: &str, memory: bool) -> Vec<u8> {
    let ty = f.ty;
    let output = if method.starts_with("checked_") {
        format!("Option<{ty}>")
    } else {
        ty.to_owned()
    };
    let source = format!(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl,I256,U256}};
        #[contract] pub struct Price;
        #[contractimpl] impl Price {{
            pub fn run(x:{ty},y:{ty})->{output} reads {{}} {{ x.{method}(&y) }}
        }}"
    );
    if memory {
        memory_artifact(&source)
    } else {
        artifact(&source)
    }
}

fn difference(wasm: &[u8], f: Format, method: &str, import: &str, memory: bool) -> Bool {
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let args = [x.clone(), y.clone()];
    let mut trace = Trace {
        trap: Bool::and(&[f.valid(&x), f.valid(&y)]).not(),
        events: vec![],
        replies: vec![],
    };
    let a = f.extend(&x.extract(63, 8), 8);
    let b = f.extend(&y.extract(63, 8), 8);
    let mut guard = vec![f.immediate(&x), f.immediate(&y)];
    let result = match method.trim_start_matches("checked_") {
        "add" => a.bvadd(&b),
        "sub" => a.bvsub(&b),
        "mul" => {
            // This product is exact at width 64: two 32-bit operands.
            // Addition/subtraction above need only 57 signed payload bits.
            for value in [&a, &b] {
                guard.push(f.extend(&value.extract(31, 0), 32).eq(value));
            }
            a.bvmul(&b)
        }
        "div" => {
            guard.push(b.ne(word(0)));
            if f.signed {
                a.bvsdiv(&b)
            } else {
                a.bvudiv(&b)
            }
        }
        "rem_euclid" => {
            guard.push(b.ne(word(0)));
            if f.signed {
                let r = a.bvsrem(&b);
                let abs = b.bvslt(word(0)).ite(&b.bvneg(), &b);
                r.bvslt(word(0)).ite(&r.bvadd(&abs), &r)
            } else {
                a.bvurem(&b)
            }
        }
        _ => unreachable!(),
    };
    let payload = result.extract(55, 0);
    // This excludes wrapped negative unsigned differences as well.
    guard.push(f.extend(&payload, 8).eq(&result));
    let hit = Bool::and(&guard);
    let reply = trace.call(0, hit.not(), &args);
    let expected = hit.ite(&payload.concat(BV::from_u64(f.small, 8)), &reply);
    let module = if memory {
        Module::scalar_integer(wasm, import)
    } else {
        Module::with_imports(wasm, &[("i", import, 2)])
    };
    let (out, events) = module.scripted("run", &args, &trace.replies);
    trace.counterexample(out, &events, expected)
}

#[test]
fn all_sdk_small_word_operations_preserve_results_and_fallback_arguments() {
    for (op, unsigned, signed) in [
        ("add", "n", "v"),
        ("sub", "o", "w"),
        ("mul", "p", "x"),
        ("div", "q", "y"),
        ("rem_euclid", "r", "z"),
        ("checked_add", "H", "L"),
        ("checked_sub", "I", "M"),
        ("checked_mul", "J", "N"),
    ] {
        for (f, field) in [(format(false), unsigned), (format(true), signed)] {
            let label = format!("{}::{op}", f.ty);
            let bytes = kernel(f, op, false);
            unsat(&label, difference(&bytes, f, op, field, false));
            let memory = kernel(f, op, true);
            if memory != bytes {
                unsat(&label, difference(&memory, f, op, field, true));
            }
        }
    }
}

#[test]
fn accepting_an_extra_factor_bit_breaks_the_high_product_guard() {
    use wasmparser::{Operator, Parser, Payload};
    let f = format(false);
    let mut bytes = kernel(f, "mul", true);
    let mut sites = vec![];
    for part in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = part.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I64Const { value: 40 }, at) = op.unwrap() {
                    sites.push(at);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let at = sites[0] + 1;
    assert_eq!(bytes[at], 40);
    bytes[at] = 41;
    // 2^32 times 2^32 wraps to zero in the altered Wasm.
    let v = word((1 << 40) | f.small);
    let solver = solver_for(difference(&bytes, f, "mul", "p", true));
    solver.assert(BV::new_const("x", 64).eq(&v));
    solver.assert(BV::new_const("y", 64).eq(&v));
    assert_eq!(solver.check(), SatResult::Sat);
}

#[test]
fn merging_subtraction_has_the_same_signed_overflow_domain() {
    // Use 257 bits to compare exact mathematical results, even one past
    // either signed boundary. A wrapping 256-bit identity would not suffice.
    let x = BV::new_const("x256", 256).sign_ext(1);
    let q = BV::new_const("q56", 56);
    let raw = q.concat(BV::from_u64(13, 8));
    let neg = word(26).bvsub(&raw);
    let wrong = Bool::or(&[
        neg.extract(7, 0).ne(BV::from_u64(13, 8)),
        x.bvsub(q.sign_ext(201))
            .ne(x.bvadd(neg.extract(63, 8).sign_ext(201))),
    ]);
    let min = BV::from_u64(1 << 55, 56);
    unsat(
        "negating an immediate subtrahend",
        Bool::and(&[q.ne(&min), wrong.clone()]),
    );
    // The exclusion of the smallest immediate is necessary.
    let solver = solver_for(wrong);
    solver.assert(q.eq(min));
    assert_eq!(solver.check(), SatResult::Sat);
}

#[test]
fn emitted_decrement_preserves_traps_and_negates_only_the_sdk_fallback() {
    let source = r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,Env,I256};
        #[contract] pub struct Price;
        #[contractimpl] impl Price {
            pub fn add(x:I256,y:I256)->I256 reads {} { x.add(&y) }
            pub fn run(e:Env,x:I256)->I256 reads {} { x.sub(&I256::from_i32(&e,1)) }
        }";
    let f = format(true);
    for memory in [false, true] {
        let bytes = if memory {
            memory_artifact(source)
        } else {
            artifact(source)
        };
        let m = if memory {
            Module::scalar_integer(&bytes, "v")
        } else {
            Module::with_imports(&bytes, &[("i", "v", 2)])
        };
        let x = BV::new_const("x", 64);
        let mut trace = Trace {
            trap: f.valid(&x).not(),
            events: vec![],
            replies: vec![],
        };
        let hit = Bool::and(&[f.immediate(&x), x.ne(word((1 << 63) | 13))]);
        let reply = trace.call(0, hit.not(), &[x.clone(), word((u64::MAX << 8) | 13)]);
        let expected = hit.ite(&x.bvsub(word(256)), &reply);
        let (out, events) = m.scripted("run", &[x], &trace.replies);
        unsat(
            "I256 decrement",
            trace.counterexample(out, &events, expected),
        );
    }
}

#[test]
fn narrow_to_wide_conversions_never_need_a_host_object_unless_they_wrap() {
    let x = BV::new_const("x", 64);
    for (source, dest, expression, tag, reject_negative) in [
        ("u32", "u64", "x as u64", 6, false),
        ("i32", "i64", "x as i64", 7, false),
        ("u32", "u128", "x as u128", 10, false),
        ("i32", "i128", "x as i128", 11, false),
        ("u32", "i128", "x as i128", 11, false),
        ("i32", "u128", "u128::from_i32(x)", 10, true),
        ("u32", "U256", "U256::from_u32(&e,x)", 12, false),
        ("i32", "I256", "I256::from_i32(&e,x)", 13, false),
    ] {
        let f = format!(
            r"#![dialect(Rust)]
            #![soroban]
            use soroban_sdk::{{contract,contractimpl,Env,I256,U256}};
            #[contract] pub struct Widen;
            #[contractimpl] impl Widen {{
                pub fn run(e:Env,x:{source})->{dest} reads {{}} {{ {expression} }}
            }}"
        );
        let signed = source == "i32";
        let payload = x.extract(63, 32);
        let wide = if signed {
            payload.sign_ext(24)
        } else {
            payload.zero_ext(24)
        };
        let mut bad = x.extract(31, 0).ne(u32v(if signed { 5 } else { 4 }));
        if reject_negative {
            bad = Bool::or(&[bad, payload.bvslt(u32v(0))]);
        }
        prove(
            expression,
            &artifact(&f),
            std::slice::from_ref(&x),
            Outcome {
                word: wide.concat(BV::from_u64(tag, 8)),
                trap: bad,
            },
        );
    }
}
