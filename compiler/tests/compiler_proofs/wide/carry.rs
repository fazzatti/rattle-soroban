//! Check the generated instructions, imports and actual vector writes.
//! The arithmetic oracle uses independent radix digits and a telescoping
//! certificate, avoiding a monolithic nonlinear 256-bit SMT query.
use super::*;
use z3::ast::{Ast, Int};

#[path = "carry/replay.rs"]
mod replay;
#[path = "carry/sum.rs"]
mod sum;

const VECTOR: (&str, &str, usize) = ("v", "g", 2);
const COUNT: u64 = (2 << 32) | 4;

fn kernel(primitive: &str, wire: &str, extra: bool, split: bool) -> Vec<u8> {
    let inputs = if extra { "abcd" } else { "abc" };
    let args = inputs
        .chars()
        .map(|v| format!("{v}:{wire}"))
        .collect::<Vec<_>>()
        .join(",");
    let mut body = String::new();
    if primitive != wire {
        for name in inputs.chars() {
            body.push_str(&format!("let {name}={name} as {primitive};"));
        }
    }
    let call = if extra {
        "a.carrying_mul_add(b,c,d)"
    } else {
        "a.carrying_mul(b,c)"
    };
    if split {
        let result = if primitive == wire {
            "(lo,hi)".to_string()
        } else {
            format!("(lo as {wire},hi as {wire})")
        };
        body.push_str(&format!("let (lo,hi)={call};{result}"));
    } else {
        body.push_str(call);
    }
    compile(&args, &format!("({wire},{wire})"), &body)
}

// Treat each 32-bit cross-product as an independent integer in its exact
// range. Check that the three base-2^32 carries in the emitted high limb
// compute the full product's quotient with no overflowing intermediate.
#[test]
fn the_four_partial_products_cover_both_halves_without_overflow() {
    let b = Int::from(1u64 << 32);
    let square = &b * &b;
    let max = u64::from(u32::MAX).pow(2);
    let [p, q, r, s] = ["p", "q", "r", "s"].map(Int::new_const);
    let mut bounds = vec![];
    for digit in [&p, &q, &r, &s] {
        bounds.extend([digit.ge(0), digit.le(max)]);
    }
    let mut split = |name: &str, n: &Int| {
        let lo = Int::new_const(format!("low_{name}"));
        let hi = Int::new_const(format!("high_{name}"));
        bounds.extend([lo.ge(0), lo.lt(&b), n.eq(&hi * &b + &lo)]);
        (lo, hi)
    };
    let (lo0, carry0) = split("p", &p);
    let t = &q + carry0;
    let (cross, carry1) = split("t", &t);
    let u = &r + cross;
    let (lo1, carry2) = split("u", &u);
    let high = &s + carry1 + carry2;
    let full = &p + (&q + &r) * &b + &s * &square;
    let low = lo0 + lo1 * &b;
    let wrong = Bool::or(&[
        t.ge(&square),
        u.ge(&square),
        high.ge(&square),
        high.lt(0),
        low.ge(&square),
        low.lt(0),
        full.ne(&high * &square + low),
    ]);
    unsat(
        "upper 64 bits from four exact cross-products",
        Bool::and(&[Bool::and(&bounds), wrong]),
    );
}

#[test]
fn two_low_word_additions_can_independently_propagate_carry() {
    let [p, c, d] = ["p", "c", "d"].map(|n| BV::new_const(n, 64));
    let one = p.bvadd(&c);
    let two = one.bvadd(&d);
    let carry = flag(one.bvult(&c), 2).bvadd(flag(two.bvult(&d), 2));
    let exact = p.zero_ext(2).bvadd(c.zero_ext(2)).bvadd(d.zero_ext(2));
    unsat("both low-word carries", exact.ne(carry.concat(two)));
}

// B=2^64. A cell's largest input is (B-1)^2 + 2(B-1), exactly
// u128::MAX. Its upper and lower digits are consequently both in [0,B).
// Treat each digit product and outgoing carry as an independent integer.
// The row balances telescope for ANY carries, hence also for the upper
// digits selected below. The product coefficients are the schoolbook
// expansion of A*B, with both addends included at their original weight.
#[test]
fn each_carry_cancels_at_the_next_digit_and_the_final_one_is_retained() {
    let max = u128::from(u64::MAX);
    assert_eq!(max * max + 2 * max, u128::MAX);
    for digits in [1usize, 2] {
        let base = Int::from(1u64 << 32) * Int::from(1u64 << 32);
        let mut weights = vec![Int::from(1)];
        for i in 1..2 * digits {
            weights.push(&weights[i - 1] * &base);
        }
        let mut out = vec![];
        let mut exact = Int::from(0);
        for (i, weight) in weights.iter().take(digits).enumerate() {
            let c = Int::new_const(format!("c{i}"));
            exact += &c * weight;
            out.push(c);
        }
        for i in 0..digits {
            let mut carry = Int::new_const(format!("d{i}"));
            exact += &carry * &weights[i];
            for j in 0..digits {
                let product = Int::new_const(format!("product{i}_{j}"));
                exact += &product * &weights[i + j];
                let next = Int::new_const(format!("carry{i}_{j}"));
                out[i + j] = &out[i + j] + product + carry - &next * &base;
                carry = next;
            }
            out.push(carry);
        }
        let reconstructed = out
            .iter()
            .zip(weights)
            .fold(Int::from(0), |s, (d, w)| s + d * w);
        unsat(
            &format!("all {digits} rows preserve the full value"),
            reconstructed.ne(exact),
        );
    }
}

fn product_high(x: &BV, y: &BV) -> BV {
    let low = |v: &BV| v.extract(31, 0).zero_ext(32);
    let high = |v: &BV| v.extract(63, 32).zero_ext(32);
    let first = low(x).bvmul(low(y));
    let second = high(&first).bvadd(high(x).bvmul(low(y)));
    let third = low(&second).bvadd(low(x).bvmul(high(y)));
    high(x)
        .bvmul(high(y))
        .bvadd(high(&second))
        .bvadd(high(&third))
}

// Connect each actual multiply and carry instruction to the checked
// identities above. The two 64-bit additions each need a carry bit.
fn expected([a, b, c, d]: [BV; 4]) -> [BV; 2] {
    let width = a.get_size();
    let n = width / 64;
    let digit = |x: &BV, i: u32| x.extract(i * 64 + 63, i * 64);
    let mut out = (0..n).map(|i| digit(&c, i)).collect::<Vec<_>>();
    for i in 0..n {
        let mut carry = digit(&d, i);
        for j in 0..n {
            let entry = &mut out[(i + j) as usize];
            let x = digit(&a, i);
            let y = digit(&b, j);
            let first = x.bvmul(&y).bvadd(&*entry);
            let second = first.bvadd(&carry);
            carry = product_high(&x, &y)
                .bvadd(flag(first.bvult(&*entry), 64))
                .bvadd(flag(second.bvult(&carry), 64));
            *entry = second;
        }
        out.push(carry);
    }
    std::array::from_fn(|part| {
        let start = part * n as usize;
        out[start..start + n as usize]
            .iter()
            .rev()
            .cloned()
            .reduce(|a, b| a.concat(b))
            .unwrap()
            .simplify()
    })
}

pub(super) fn compare(
    bytes: &[u8],
    mut imports: Vec<(&str, &str, usize)>,
    args: &[BV],
    mut trace: Trace,
    result: [BV; 2],
) -> Bool {
    let returned = trace.call(
        imports.len(),
        Bool::from_bool(true),
        &[word(4), word(COUNT)],
    );
    imports.push(VECTOR);
    let module = Module::with_imports(bytes, &imports);
    let (actual, events) = module.scripted("run", args, &trace.replies);
    let publish = events.last().unwrap();
    let wrong = Bool::or(&[
        publish.word_at(0).ne(&result[0]),
        publish.word_at(8).ne(&result[1]),
    ]);
    Bool::or(&[
        trace.counterexample(actual, &events, returned),
        Bool::and(&[publish.enabled.clone(), wrong]),
    ])
    .simplify()
}

fn inputs(extra: bool) -> Vec<BV> {
    (0..if extra { 4 } else { 3 })
        .map(|i| BV::new_const(format!("argument{i}"), 64))
        .collect()
}

#[test]
fn full_u32_and_narrow_promotions_preserve_both_digits() {
    for (primitive, width, split) in [
        ("u8", 8, true),
        ("u16", 16, true),
        ("usize", 32, true),
        ("u32", 32, false),
    ] {
        for extra in [false, true] {
            let bytes = kernel(primitive, "u32", extra, split);
            let args = inputs(extra);
            let bad = args
                .iter()
                .map(|v| v.extract(31, 0).ne(u32v(4)))
                .collect::<Vec<_>>();
            let trace = Trace {
                trap: Bool::or(&bad),
                events: vec![],
                replies: vec![],
            };
            let [a, b, c, d] = std::array::from_fn(|i| {
                args.get(i).map_or_else(
                    || word(0),
                    |v| v.extract(31 + width, 32).zero_ext(64 - width),
                )
            });
            let exact = a.bvmul(b).bvadd(c).bvadd(d);
            let halves = std::array::from_fn(|i| {
                let start = i as u32 * width;
                let digit = exact.extract(start + width - 1, start);
                let promoted = if width == 32 {
                    digit
                } else {
                    digit.zero_ext(32 - width)
                };
                promoted.concat(u32v(4))
            });
            unsat(
                &format!("unsigned carry {primitive} extra={extra}"),
                compare(&bytes, vec![], &args, trace, halves),
            );
        }
    }
}

// Normalize only the test for an immediate payload. Prove the
// equivalence once on an arbitrary word pair rather than forcing the
// solver to bit-blast a whole product to reestablish the same fact.
fn unsigned_fit(value: &BV) -> Bool {
    let low = value.extract(63, 0);
    let high = value.extract(127, 64);
    low.bvlshr(word(56)).bvor(&high).eq(word(0))
}

#[test]
fn the_unsigned_payload_guard_is_exact_for_every_wide_pair() {
    let value = BV::new_const("value", 128);
    let limit = BV::from_u64(1u64 << 56, 128);
    unsat(
        "an unsigned immediate is below 2^56",
        unsigned_fit(&value).xor(value.bvult(limit)),
    );
}

fn encode(f: Format, result: &BV, t: &mut Trace) -> BV {
    assert!(!f.signed);
    if f.width == 64 {
        return f.pack(result, &Bool::from_bool(false), t);
    }
    f.encode_with_fit(result, &Bool::from_bool(false), t, unsigned_fit(result))
}

fn wide(bytes: &[u8], f: Format, args: &[BV], split: bool) -> Bool {
    let mut trace = Trace {
        trap: Bool::or(&args.iter().map(|v| f.valid(v).not()).collect::<Vec<_>>()),
        events: vec![],
        replies: vec![],
    };
    let unpack = |trace: &mut Trace| {
        std::array::from_fn(|i| {
            f.unpack(
                &args.get(i).cloned().unwrap_or_else(|| word(f.small)),
                trace,
            )
        })
    };
    let [lo, mut hi] = expected(unpack(&mut trace));
    let low = encode(f, &lo, &mut trace);
    if split {
        // Independent access replies also check failure in either read.
        // Immutable SDK number objects supply the same limbs on repeat.
        hi = expected(unpack(&mut trace))[1].clone();
    }
    let high = encode(f, &hi, &mut trace);
    compare(bytes, f.imports.to_vec(), args, trace, [low, high])
}

#[test]
fn wide_immediate_and_object_operands_obey_all_import_guards_and_limb_orders() {
    for f in [FORMATS[0], FORMATS[2]] {
        for extra in [false, true] {
            for split in [false, true] {
                let bytes = kernel(f.ty, f.ty, extra, split);
                unsat(
                    &format!("unsigned carry {} extra={extra} split={split}", f.ty),
                    wide(&bytes, f, &inputs(extra), split),
                );
            }
        }
    }
}
