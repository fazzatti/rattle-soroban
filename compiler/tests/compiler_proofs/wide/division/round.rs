//! Extract the loop between the decoded loop header and its sole back
//! edge. There are no calls, memory operations or early exits in this step.
use super::*;
use wasm_encoder::{self as w, ValType::I64};
use z3::ast::Int;

// Each projection executes exactly the same bytes on free initial locals.
// Removing the tail br_if leaves its condition as the single stack value.
fn project(code: &[u8], args: &[BV], slot: Option<u32>) -> Outcome {
    let mut m = w::Module::new();
    let mut types = w::TypeSection::new();
    types.ty().function(vec![I64; args.len()], [I64]);
    m.section(&types);
    m.section(w::FunctionSection::new().function(0));
    m.section(w::ExportSection::new().export("step", w::ExportKind::Func, 0));
    let mut body = w::Function::new([]);
    body.raw(code.iter().copied());
    if let Some(i) = slot {
        body.instruction(&I::Drop).instruction(&I::LocalGet(i));
    } else {
        body.instruction(&I::I64ExtendI32U);
    }
    body.instruction(&I::End);
    m.section(w::CodeSection::new().function(&body));
    Module::parse(&m.finish()).run("step", args)
}

fn difference(code: &[u8]) -> Bool {
    let inputs = (0..=LEFT)
        .map(|i| BV::new_const(format!("local{i}"), 64))
        .collect::<Vec<_>>();
    let [_, _, _, q, rlo, dlo, dhi, _, rhi, count] = &inputs[..] else {
        unreachable!()
    };
    let r = rhi.concat(rlo);
    let d = dhi.concat(dlo);
    // Work at 129 bits. The emitted shift is only 128 bits wide and must
    // be justified by the bound on the dividend prefix before each step.
    let appended = r.concat(q.extract(63, 63));
    let divisor = d.zero_ext(1);
    let take = appended.bvuge(&divisor);
    let next = take.ite(&appended.bvsub(&divisor), &appended);
    let mut wrong = vec![
        next.bvuge(&divisor),
        next.extract(128, 128).ne(BV::from_u64(0, 1)),
    ];
    for (slot, expected) in [
        (Some(Q_LO), q.extract(62, 0).concat(flag(take, 1))),
        (Some(R_LO), next.extract(63, 0)),
        (Some(R_HI), next.extract(127, 64)),
        (Some(LEFT), count.bvsub(word(1))),
        // br_if consumes the raw i32, not a canonical boolean. For
        // every live count 1..=64, wrapping loses no high bits and
        // the exact decrement is nonzero iff a round remains.
        (None, count.bvsub(word(1))),
    ] {
        wrong.push(inequivalence(project(code, &inputs, slot), total(expected)));
    }
    Bool::and(&[
        count.bvuge(word(1)),
        count.bvule(word(64)),
        r.bvult(&d),
        rhi.bvult(word(1 << 63)),
        Bool::or(&wrong),
    ])
}

#[test]
fn each_emitted_round_consumes_exactly_one_bit_without_losing_a_carry() {
    let bytes = FORMATS[2].bytes("x / y");
    let k = Kernel::read(&bytes);
    unsat(
        "division round and remaining count",
        difference(&bytes[k.step.clone()]),
    );

    // Mutate only a located comparison. Keep the original round boundaries
    // so the sentry cannot produce a false success by rejecting the mutant.
    for pc in [k.compare, k.borrow] {
        let mut changed = bytes.clone();
        changed[pc] = 0x56; // i64.gt_u in place of i64.ge_u or i64.lt_u
        Validator::new().validate_all(&changed).unwrap();
        let solver = solver_for(difference(&changed[k.step.clone()]));
        assert_eq!(solver.check(), SatResult::Sat);
    }
}

#[test]
fn the_first_high_prefix_and_all_64_following_bits_form_one_unsigned_division() {
    // Wasm div_u and rem_u split the high limb H into H = q*D + r.
    // If D has a high limb then H < D, so q=0 and r=H. The fast path
    // with r=0 can divide the low word directly and concatenate.
    let base = Int::from(u64::MAX) + 1;
    let divisor = Int::new_const("divisor");
    let q = Int::new_const("quotient");
    let r = Int::new_const("remainder");
    let prefix = &q * &divisor + &r;
    let low_q = Int::new_const("low_quotient");
    let low = &low_q * &divisor + &r;
    unsat(
        "combining independently divided limbs with no high remainder",
        ((&q * &divisor) * &base + low).ne((&q * &base + low_q) * &divisor + &r),
    );

    // Before round j, prefix < limit = 2^(64+j). The first limit is 2^64
    // and the last pre-shift limit is 2^127. Every nonnegative prefix
    // decomposes uniquely when D>0 and 0<=R<D.
    let limit = Int::new_const("prefix_limit");
    let bit = Int::new_const("input_bit");
    let next = &prefix * 2 + &bit;
    let twice = &r * 2 + &bit;
    for digit in [0, 1] {
        let chosen = if digit == 1 {
            twice.ge(&divisor)
        } else {
            twice.lt(&divisor)
        };
        let remainder = &twice - &divisor * digit;
        let quotient = &q * 2 + digit;
        unsat(
            "quotient digit preserves the exact prefix decomposition",
            Bool::and(&[
                divisor.gt(0),
                q.ge(0),
                r.ge(0),
                r.lt(&divisor),
                prefix.lt(&limit),
                bit.ge(0),
                bit.le(1),
                chosen,
                Bool::or(&[
                    r.ge(&limit),
                    next.ge(&limit * 2),
                    remainder.lt(0),
                    remainder.ge(&divisor),
                    next.ne(quotient * &divisor + remainder),
                ]),
            ]),
        );
    }

    // Low-limb reuse must not overwrite an unread dividend bit.
    let raw = BV::new_const("low_dividend", 64);
    let digits = BV::new_const("quotient_digits", 64);
    let mut window = raw.clone();
    let mut wrong = Vec::new();
    for i in (0..64).rev() {
        wrong.push(window.extract(63, 63).ne(raw.extract(i, i)));
        window = window.extract(62, 0).concat(digits.extract(i, i));
    }
    wrong.push(window.ne(&digits));
    unsat("dividend suffix and quotient prefix", Bool::or(&wrong));
}

#[test]
fn the_signed_minimum_exception_and_euclidean_adjustment_are_exact() {
    let d = Int::new_const("magnitude_divisor");
    let q = Int::new_const("magnitude_quotient");
    let r = Int::new_const("magnitude_remainder");
    let a = &q * &d + &r;
    let limit = Int::from(1u128 << 127);
    let valid = Bool::and(&[
        d.ge(1),
        d.le(&limit),
        q.ge(0),
        r.ge(0),
        r.lt(&d),
        a.le(&limit),
    ]);
    // A positive quotient of magnitude 2^127 requires |x|=2^127
    // and |y|=1. Both inputs must then be negative to get that sign.
    unsat(
        "signed quotient has a single overflowing magnitude pair",
        Bool::and(&[
            valid.clone(),
            Bool::or(&[
                q.gt(&limit),
                r.ge(&limit),
                q.eq(&limit).xor(Bool::and(&[a.eq(&limit), d.eq(1)])),
            ]),
        ]),
    );

    // For negative x and nonzero r, both signs of y give D-r.
    // The frontend computes its companion quotient with opposite shifts.
    let euclidean = &d - &r;
    let dividend = -&a;
    unsat(
        "Euclidean remainder after truncation toward zero",
        Bool::and(&[
            valid,
            r.gt(0),
            Bool::or(&[
                euclidean.le(0),
                euclidean.ge(&d),
                dividend.ne((-&q - 1) * &d + &euclidean),
                dividend.ne((&q + 1) * (-&d) + &euclidean),
            ]),
        ]),
    );
}

#[test]
fn skipped_rounds_consume_only_dividend_bits_that_cannot_emit_a_one() {
    let bytes = FORMATS[2].bytes("x % y");
    let k = Kernel::read(&bytes);
    let mut code = bytes[k.prefix.clone()].to_vec();
    // Supply the dummy branch operand removed by project. The normalizing
    // code is stack-neutral. Even the scratch local starts unconstrained.
    I::I32Const(0).encode(&mut code);
    let mut locals = (0..=WIDTH)
        .map(|i| BV::new_const(format!("prefix_local{i}"), 64))
        .collect::<Vec<_>>();
    locals[LEFT as usize] = word(64);
    locals[R_HI as usize] = word(0);
    let q = &locals[Q_LO as usize];
    let carry = &locals[R_LO as usize];
    let dh = &locals[6];
    let d = dh.concat(&locals[5]);
    let read = |slot| project(&code, &locals, Some(slot));
    let [count, lo, hi, suffix] = [LEFT, R_LO, R_HI, Q_LO].map(read);
    let n = &count.word;
    // The dispatch proof places smaller divisors in the digit loop.
    // A native high-word remainder is below D. If D is wide we
    // arrive here only when the dividend is at least D, so H >= D.high.
    let live = Bool::and(&[
        d.bvuge(word(1 << 63).zero_ext(64)),
        carry.ne(word(0)),
        carry.zero_ext(64).bvult(&d),
        carry.bvuge(dh),
    ]);
    // Characterize the decomposition independently of clz or Wasm's
    // masked shift counts. The skipped prefix divided by D must have
    // quotient zero. The suffix retains every bit needed by the loop.
    let remaining = carry.concat(q).bvlshr(n.zero_ext(64));
    let shifted = q.bvshl(word(64).bvsub(n));
    let wrong = Bool::or(&[
        count.trap,
        lo.trap,
        hi.trap,
        suffix.trap,
        n.bvult(word(1)),
        n.bvugt(word(64)),
        remaining.bvuge(&d),
        hi.word.concat(lo.word).ne(&remaining),
        suffix.word.ne(shifted),
        Bool::and(&[carry.eq(dh), n.ne(word(1))]),
    ]);
    bitvector_unsat(
        "division skips only a zero quotient prefix and keeps the exact remaining bits",
        Bool::and(&[live, wrong]),
    );

    // Sign-extending a high bit from the unsigned low word would leak
    // extra ones into the saved remainder. Change the actual Wasm byte.
    let mut sites = vec![];
    for p in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(f) = p.unwrap() {
            for op in f.get_operators_reader().unwrap().into_iter_with_offsets() {
                let (op, pos) = op.unwrap();
                if k.prefix.contains(&pos) && matches!(op, Op::I64ShrU) {
                    sites.push(pos);
                }
            }
        }
    }
    assert_eq!(sites.len(), 2);
    let mut changed = bytes.clone();
    changed[sites[1]] = 0x87; // i64.shr_s
    let a = (1u128 << 100) | (1 << 63);
    let d = 1u128 << 100;
    let expected = replay::Answer::Value(a % d);
    assert_eq!(replay::guest(FORMATS[2], &bytes)(a, d), expected);
    assert_ne!(replay::guest(FORMATS[2], &changed)(a, d), expected);
}

#[test]
fn every_possible_remainder_width_matches_rust_on_either_side_of_a_bit_boundary() {
    let f = FORMATS[2];
    for op in ["x / y", "x % y"] {
        let bytes = f.bytes(op);
        let mut run = replay::guest(f, &bytes);
        for exp in 1..128 {
            let base = 1u128 << exp;
            for d in [base - 1, base, base + 1] {
                for a in [
                    d - 1,
                    d,
                    d + 1,
                    u128::MAX,
                    (1u128 << 64) | 0xa55a_0011_ffff_0080,
                ] {
                    let result = if op == "x / y" { a / d } else { a % d };
                    assert_eq!(
                        run(a, d),
                        replay::Answer::Value(result),
                        "{op} for {a}, {d}"
                    );
                }
            }
        }
    }
}
