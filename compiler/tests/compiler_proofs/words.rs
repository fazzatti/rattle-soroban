//! Direct specifications for word operations and source control flow.
use super::*;

fn encoded(value: BV, signed: bool) -> BV {
    value.concat(u32v(if signed { 5 } else { 4 }))
}

fn bad(value: &BV, signed: bool) -> Bool {
    value.extract(31, 0).ne(u32v(if signed { 5 } else { 4 }))
}

#[test]
fn comparisons_and_bitwise_preserve_word_order() {
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let a = x.extract(63, 32);
    let b = y.extract(63, 32);
    for (signed, ty) in [(true, "i32"), (false, "u32")] {
        let inputs = format!("a: {ty}, b: {ty}");
        let check = |expression: &str, ret: &str, expected: BV| {
            prove(
                &format!("{ty} {expression}"),
                &compile(&inputs, ret, expression),
                &[x.clone(), y.clone()],
                Outcome {
                    word: expected,
                    trap: Bool::or(&[bad(&x, signed), bad(&y, signed)]),
                },
            );
        };
        let less = if signed { a.bvslt(&b) } else { a.bvult(&b) };
        let greater = if signed { a.bvsgt(&b) } else { a.bvugt(&b) };
        for (expr, test) in [
            ("a == b", a.eq(&b)),
            ("a != b", a.ne(&b)),
            ("a < b", less.clone()),
            ("a > b", greater.clone()),
            ("a <= b", greater.not()),
            ("a >= b", less.not()),
        ] {
            check(expr, "bool", flag(test, 64));
        }
        for (expr, result) in [
            ("a & b", a.bvand(&b)),
            ("a | b", a.bvor(&b)),
            ("a ^ b", a.bvxor(&b)),
            ("a.min(b)", less.ite(&a, &b)),
            ("a.max(b)", greater.ite(&a, &b)),
        ] {
            check(expr, ty, encoded(result, signed));
        }
        let wide = |v: &BV| {
            if signed {
                v.sign_ext(32)
            } else {
                v.zero_ext(32)
            }
        };
        let sum = wide(&a).bvadd(wide(&b));
        check(
            "a.midpoint(b)",
            ty,
            encoded(sum.bvsdiv(word(2)).extract(31, 0), signed),
        );
        let delta = wide(&a).bvsub(wide(&b));
        let magnitude = delta.bvslt(word(0)).ite(&delta.bvneg(), &delta);
        check(
            "a.abs_diff(b)",
            "u32",
            encoded(magnitude.extract(31, 0), false),
        );
    }
}

#[test]
fn permutations_rotate_with_the_guest_width() {
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let a = x.extract(63, 32);
    let n = y.extract(63, 32);
    for (signed, ty) in [(true, "i32"), (false, "u32")] {
        for (name, expected) in [
            ("rotate_left", a.bvrotl(&n)),
            ("rotate_right", a.bvrotr(&n)),
            ("unbounded_shl", a.bvshl(&n)),
            (
                "unbounded_shr",
                if signed { a.bvashr(&n) } else { a.bvlshr(&n) },
            ),
        ] {
            let args = format!("a:{ty},n:u32");
            prove(
                &format!("{ty} {name}"),
                &compile(&args, ty, &format!("a.{name}(n)")),
                &[x.clone(), y.clone()],
                Outcome {
                    word: encoded(expected, signed),
                    trap: Bool::or(&[bad(&x, signed), bad(&y, false)]),
                },
            );
        }
        for (name, k) in [("reverse_bits", 1), ("swap_bytes", 8)] {
            let mut expected = a.extract(k - 1, 0);
            for i in 1..32 / k {
                expected = expected.concat(a.extract(k * i + k - 1, k * i));
            }
            prove(
                &format!("{ty} {name}"),
                &compile(&format!("a:{ty}"), ty, &format!("a.{name}()")),
                std::slice::from_ref(&x),
                Outcome {
                    word: encoded(expected, signed),
                    trap: bad(&x, signed),
                },
            );
        }
    }
}

#[test]
fn counts_use_each_bit_exactly_once() {
    let x = BV::new_const("x", 64);
    let a = x.extract(63, 32);
    for (name, target) in [("zeros", 0), ("ones", 1)] {
        let matches = |i| a.extract(i, i).eq(BV::from_u64(target, 1));
        let count = |test| flag(test, 32);
        let mut total = u32v(0);
        let mut leading = u32v(0);
        let mut trailing = u32v(0);
        let mut high = Bool::from_bool(true);
        let mut low = Bool::from_bool(true);
        for i in 0..32 {
            total = total.bvadd(count(matches(i)));
            high = Bool::and(&[high, matches(31 - i)]);
            low = Bool::and(&[low, matches(i)]);
            leading = leading.bvadd(count(high.clone()));
            trailing = trailing.bvadd(count(low.clone()));
        }
        for (prefix, expected) in [
            ("count", total),
            ("leading", leading),
            ("trailing", trailing),
        ] {
            let expression = format!("a.{prefix}_{name}()");
            prove(
                &expression,
                &compile("a:u32", "u32", &expression),
                std::slice::from_ref(&x),
                Outcome {
                    word: encoded(expected, false),
                    trap: bad(&x, false),
                },
            );
        }
    }
}

#[test]
fn branches_locals_short_circuit_and_early_returns() {
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let ok = BV::new_const("ok", 64);
    let args = [x.clone(), y.clone(), ok.clone()];
    let input = "a:i32, b:i32, ok:bool";
    let invalid = Bool::or(&[bad(&x, true), bad(&y, true), ok.bvugt(word(1))]);
    let choice = ok.eq(word(1)).ite(&y, &x).extract(63, 32);
    let value = choice
        .eq(u32v(1 << 31))
        .ite(&u32v(i32::MAX as u32), &choice.bvneg());
    let bounded = choice.bvsgt(u32v(123)).ite(&u32v(123), &choice);
    let expected = choice.bvslt(u32v(0)).ite(&value, &bounded);
    prove(
        "local write, return and join",
        &compile(
            input,
            "i32",
            "let mut v=a; if ok { v=b; } if v<0 {return v.saturating_abs();} v.clamp(0,123)",
        ),
        &args,
        Outcome {
            word: encoded(expected, true),
            trap: invalid.clone(),
        },
    );
    let nonzero = y.extract(63, 32).ne(u32v(0));
    let yes = ok.eq(word(1));
    for (expr, next) in [
        ("ok && { assert!(b != 0); a == b }", yes.clone()),
        ("!ok || { assert!(b != 0); a == b }", yes.clone()),
    ] {
        let success = yes.ite(&x.eq(&y), &Bool::from_bool(expr.starts_with('!')));
        let fault = Bool::and(&[next, nonzero.not()]);
        prove(
            expr,
            &compile(input, "bool", expr),
            &args,
            Outcome {
                word: flag(success, 64),
                trap: Bool::or(&[invalid.clone(), fault]),
            },
        );
    }
}

// Bridge the decoded loop to a recurrence, then prove its invariant.
// Splitting these claims avoids bit-blasting 16 dependent multiplications.
#[test]
fn fixed_iteration_square_root_is_the_floor() {
    use z3::ast::Int;
    let x = BV::new_const("input", 64);
    let n = x.extract(63, 32).zero_ext(32);
    let mut r = word(0);
    let arbitrary = BV::new_const("prefix", 64);
    let mut wrong = Vec::new();
    for k in (0..16).rev() {
        let m = 1u64 << k;
        let candidate = r.bvor(word(m));
        r = candidate.bvmul(&candidate).bvule(&n).ite(&candidate, &r);
        // At entry to a round r is a prefix of 16 bits, with the tested
        // bit and all lower bits clear. OR adds m and preserves the prefix
        // for the next round. Candidate squares are exact in 64 bits.
        let prefix = arbitrary.bvand(word(65536 - 2 * m));
        let trial = prefix.bvor(word(m));
        wrong.push(trial.ne(prefix.bvadd(word(m))));
        wrong.push(trial.bvugt(word(65535)));
        wrong.push(trial.bvand(word(m - 1)).ne(word(0)));
    }
    unsat("isqrt aligned candidates", Bool::or(&wrong));
    prove(
        "u32 isqrt recurrence",
        &compile("a:u32", "u32", "a.isqrt()"),
        std::slice::from_ref(&x),
        Outcome {
            word: encoded(r.extract(31, 0), false),
            trap: bad(&x, false),
        },
    );
    // Base r=0, 2*m=65536 covers every u32. After the last round m=1,
    // so the following postcondition characterizes floor(sqrt(n)).
    let r = Int::new_const("root");
    let n = Int::new_const("radicand");
    let m = Int::new_const("bit");
    let square = |v: &Int| v * v;
    let initial = Bool::and(&[n.ge(0), n.lt(1i64 << 32)]);
    let bracket = |lo: &Int, width: &Int| {
        Bool::and(&[lo.ge(0), square(lo).le(&n), square(&(lo + width)).gt(&n)])
    };
    unsat(
        "isqrt initial bracket",
        Bool::and(&[initial, bracket(&Int::from(0), &Int::from(65536)).not()]),
    );
    let trial = &r + &m;
    let next = square(&trial).le(&n).ite(&trial, &r);
    unsat(
        "isqrt inductive step",
        Bool::and(&[m.gt(0), bracket(&r, &(&m * 2)), bracket(&next, &m).not()]),
    );
}
