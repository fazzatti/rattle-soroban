//! Arithmetic obligations for the two decoded square root stages.
//! Use the defining quotient/remainder equations of unsigned Wasm
//! division. All quantities here are mathematical integers unless a
//! test explicitly observes the limited width of a machine word.
use super::*;
use z3::ast::Int;

fn square(x: &Int) -> Int {
    x * x
}

fn bracket(root: &Int, n: &Int) -> Bool {
    Bool::and(&[root.ge(0), square(root).le(n), square(&(root + 1)).gt(n)])
}

#[test]
fn newton_never_crosses_the_floor_and_strictly_descends_until_exact() {
    let [n, s, q, r, floor] = ["n", "s", "q", "r", "floor"].map(Int::new_const);
    unsat(
        "a nonzero native input has a positive root fitting a small integer",
        Bool::and(&[
            n.gt(0),
            n.le(u64::MAX),
            bracket(&floor, &n),
            Bool::or(&[floor.le(0), floor.ge(1u64 << 32)]),
        ]),
    );
    // The initial seed is a positive power of two above sqrt(n),
    // verified against each two-bit interval in the instruction proof.
    let step = Bool::and(&[
        n.gt(0),
        bracket(&floor, &n),
        s.ge(&floor),
        s.le(1u64 << 32),
        q.ge(0),
        r.ge(0),
        r.lt(&s),
        n.eq(&s * &q + &r),
    ]);
    unsat(
        "the native quotient stops exactly at the floor",
        Bool::and(&[step, q.ge(&s).xor(s.eq(&floor))]),
    );
    // If s+q < 2*floor, then floor² - n is the positive sum
    // (s-floor)² + s*(2*floor-s-q-1) + (s-r), a contradiction.
    let sum = &s + &q;
    let gap = &floor * 2 - &sum - 1;
    let difference = square(&(&s - &floor)) + &s * &gap + (&s - &r);
    unsat(
        "factor the Newton remainder below the target square",
        (square(&floor) - (&s * &q + &r)).ne(&difference),
    );
    unsat(
        "a Newton update cannot go below the integer root",
        Bool::and(&[s.gt(0), r.lt(&s), sum.lt(&floor * 2), difference.le(0)]),
    );
    let next = sum.div(2);
    unsat(
        "the continuing estimate fits, is nonzero and strictly decreases",
        Bool::and(&[
            floor.ge(1),
            sum.ge(&floor * 2),
            q.lt(&s),
            s.le(1u64 << 32),
            Bool::or(&[next.lt(&floor), next.ge(&s), sum.ge(1u64 << 33)]),
        ]),
    );
}

#[test]
fn normalization_preserves_every_input_bit_and_places_the_highest_pair() {
    let hi = BV::new_const("hi", 64);
    let lo = BV::new_const("lo", 64);
    let shift = normalize(&hi);
    // Retain another limb to detect a lost bit in the full left shift.
    let scaled = hi.concat(&lo).zero_ext(64).bvshl(shift.zero_ext(128));
    let high = scaled.extract(127, 64);
    bitvector_unsat(
        "normalization is even and lossless",
        Bool::or(&[
            scaled.extract(191, 128).ne(word(0)),
            shift.bvand(word(1)).ne(word(0)),
            shift.bvugt(word(64)),
            hi.eq(word(0)).xor(shift.eq(word(64))),
            Bool::and(&[hi.eq(word(0)), high.ne(&lo)]),
            Bool::and(&[hi.ne(word(0)), high.bvult(word(1 << 62))]),
        ]),
    );
}

#[test]
fn every_low_digit_division_fits_and_the_only_wide_quotient_requires_correction() {
    let [h, a, u, v, g, r] = ["high", "a", "upper31", "lower33", "g", "r"].map(Int::new_const);
    let base = Int::from(1u64 << 32);
    let half = Int::from(1u64 << 31);
    let size = square(&base);
    let rest = &h - square(&a);
    unsat(
        "the high root fits 32 bits and leaves at most twice itself",
        Bool::and(&[
            h.ge(1u64 << 62),
            h.lt(&size),
            bracket(&a, &h),
            Bool::or(&[a.lt(&half), a.ge(&base), rest.lt(0), rest.gt(&a * 2)]),
        ]),
    );
    let rem = Int::new_const("remaining_high");
    let d = &rem * &half + &u;
    let facts = Bool::and(&[
        a.ge(&half),
        a.lt(&base),
        rem.ge(0),
        rem.le(&a * 2),
        u.ge(0),
        u.lt(&half),
    ]);
    unsat(
        "the dividend and high square both fit unsigned i64",
        Bool::and(&[
            facts.clone(),
            Bool::or(&[square(&a).ge(&size), d.lt(0), d.ge(&size)]),
        ]),
    );
    unsat(
        "a 33-bit quotient implies a residual below 2^64",
        Bool::and(&[
            facts,
            d.eq(&g * &a + &r),
            g.ge(0),
            r.ge(0),
            r.lt(&a),
            Bool::or(&[g.gt(&base), Bool::and(&[g.eq(&base), r.ge(&half)])]),
        ]),
    );
    // This identity connects the two discarded low parts of L to
    // the residual of the original normalized input, before correction.
    let n = &h * &size + &u * (&base * 2) + &v;
    let candidate = &a * &base + &g;
    let residual = &r * (&base * 2) + &v - square(&g);
    let difference = rest * &half + &u - &a * &g - &r;
    unsat(
        "the signed residual is exact under Euclidean division",
        (&n - square(&candidate) - residual).ne(difference * (&base * 2)),
    );
}

#[test]
fn one_correction_is_both_necessary_and_sufficient() {
    let [a, g, r, tail] = ["a", "g", "r", "tail"].map(Int::new_const);
    let b = Int::from(1u64 << 32);
    let size = square(&b);
    let t = &a * &b + &g;
    let p = &r * (&b * 2) + &tail;
    let diff = &p - square(&g);
    let facts = Bool::and(&[
        a.ge(1u64 << 31),
        a.lt(&b),
        g.ge(0),
        g.le(&b),
        r.ge(0),
        r.lt(&a),
        tail.ge(0),
        tail.lt(&b * 2),
        g.eq(&b).implies(r.lt(1u64 << 31)),
    ]);
    unsat(
        "the only high square bit occurs at B, and forces a borrow",
        Bool::and(&[
            facts.clone(),
            Bool::or(&[
                square(&g).gt(&size),
                square(&g).eq(&size).xor(g.eq(&b)),
                Bool::and(&[g.eq(&b), diff.ge(0)]),
            ]),
        ]),
    );
    unsat(
        "the signed residual cannot skip an adjacent square",
        Bool::and(&[
            facts,
            Bool::or(&[
                t.le(0),
                t.gt(&size),
                diff.lt(Int::from(1) - &t * 2),
                diff.gt(&t * 2),
                Bool::and(&[t.eq(&size), diff.ge(0)]),
            ]),
        ]),
    );
    let t = Int::new_const("candidate");
    let delta = Int::new_const("delta");
    let corrected = delta.lt(0).ite(&(&t - 1), &t);
    unsat(
        "correcting before the final shift gives the unique floor",
        Bool::and(&[
            t.gt(0),
            t.le(&size),
            delta.ge(Int::from(1) - &t * 2),
            delta.le(&t * 2),
            t.eq(&size).implies(delta.lt(0)),
            Bool::or(&[
                corrected.ge(&size),
                bracket(&corrected, &(square(&t) + delta)).not(),
            ]),
        ]),
    );
}

#[test]
fn the_65th_bits_and_modular_correction_survive_the_machine_word_cut() {
    let [a, g, r, l, sq] = ["a", "g", "r", "l", "square_low"].map(|name| BV::new_const(name, 64));
    let carry = g.eq(word(1 << 32));
    let full = flag(carry.clone(), 1).concat(&sq).zero_ext(32);
    let residual = r.concat(l.extract(32, 0));
    let t = a
        .zero_ext(33)
        .bvshl(BV::from_u64(32, 97))
        .bvadd(g.zero_ext(33));
    let corrected = t.bvsub(flag(full.bvugt(&residual), 97));
    let native = g
        .extract(63, 32)
        .bvor(flag(sq.zero_ext(33).bvugt(&residual), 32));
    let word_result = a.bvshl(word(32)).bvadd(&g).bvsub(native.zero_ext(32));
    bitvector_unsat(
        "the 65-bit candidate may wrap only before the borrow",
        Bool::and(&[
            a.bvuge(word(1 << 31)),
            a.bvult(word(1 << 32)),
            g.bvule(word(1 << 32)),
            carry.implies(r.bvult(word(1 << 31))),
            corrected.ne(word_result.zero_ext(33)),
        ]),
    );
}

#[test]
fn unscaling_a_floor_by_the_half_shift_preserves_the_floor() {
    // f=2^k, scaled input = n*f² and scaled root = t. Taking
    // q=floor(t/f) implies q*f <= t < (q+1)*f. Square these bounds
    // around t and t+1, then cancel the same positive factor f².
    let [lo, hi, t, scaled] = ["lo", "hi", "t", "scaled"].map(Int::new_const);
    unsat(
        "the scaled integer lies between the squares of the enclosing multiples",
        Bool::and(&[
            lo.ge(0),
            lo.le(&t),
            hi.gt(&t),
            bracket(&t, &scaled),
            Bool::or(&[square(&lo).gt(&scaled), square(&hi).le(&scaled)]),
        ]),
    );
    let [f, q] = ["f", "q"].map(Int::new_const);
    unsat(
        "squaring either multiple scales the square by f²",
        square(&(&q * &f)).ne(square(&q) * square(&f)),
    );
    // Set a=q², b=(q+1)² and factor=f² in this cancellation lemma.
    let [a, b, n, factor] = ["a", "b", "n", "factor"].map(Int::new_const);
    let scaled = &n * &factor;
    unsat(
        "cancel the positive scale from both bounds",
        Bool::and(&[
            factor.gt(0),
            (&a * &factor).le(&scaled),
            (&b * &factor).gt(&scaled),
            Bool::or(&[a.gt(&n), b.le(&n)]),
        ]),
    );
}
