use super::Pair;

const VALUES: [i64; 18] = [
    i64::MIN,
    i64::MIN + 1,
    -(1 << 55) - 1,
    -(1 << 55),
    -(1 << 32),
    -3,
    -2,
    -1,
    0,
    1,
    2,
    3,
    1 << 32,
    (1 << 55) - 1,
    1 << 55,
    (1 << 56) - 1,
    1 << 56,
    i64::MAX,
];

#[test]
fn signed_objects_and_immediates_share_the_same_exception_rules() {
    let p = Pair::new("words");
    for a in VALUES {
        for b in VALUES {
            p.returns(
                "signed",
                (a, b),
                (
                    a.checked_add(b),
                    a.checked_sub(b),
                    a.checked_mul(b),
                    a.checked_div(b),
                    a.checked_rem(b),
                    a.checked_rem_euclid(b),
                ),
            );
        }
    }
}

#[test]
fn unsigned_products_limits_and_zero_divisors_match_rust() {
    let p = Pair::new("words");
    for a in VALUES.map(|x| x as u64) {
        for b in VALUES.map(|x| x as u64) {
            p.returns(
                "unsigned",
                (a, b),
                (
                    a.checked_add(b),
                    a.checked_sub(b),
                    a.checked_mul(b),
                    a.checked_div(b),
                    a.checked_rem(b),
                ),
            );
        }
    }
}

#[test]
fn wrapping_discarded_bits_are_visible_on_return() {
    let p = Pair::new("words");
    for a in VALUES {
        for b in VALUES {
            p.returns(
                "wrapping",
                (a, b),
                (a.wrapping_add(b), a.wrapping_sub(b), a.wrapping_mul(b)),
            );
        }
    }
}

#[test]
fn shifts_and_boolean_algebra_preserve_the_sign_bit() {
    let p = Pair::new("words");
    for a in VALUES {
        for by in [0u32, 1, 31, 55, 56, 63, 64, 65, u32::MAX] {
            let b = -(by as i64);
            p.returns(
                "mask",
                (a, b, by),
                (a & b, a | b, a ^ b, a.checked_shl(by), a.checked_shr(by)),
            );
        }
    }
}

#[test]
fn shifts_wrap_the_count_but_powers_do_not() {
    let p = Pair::new("words");
    for a in VALUES.map(|x| x as u64) {
        for by in [0u32, 1, 2, 31, 63, 64, 65, u32::MAX] {
            p.returns(
                "up",
                (a, by),
                (a.wrapping_shl(by), a.wrapping_shr(by), a.checked_pow(by)),
            );
        }
    }
}

#[test]
fn elapsed_time_respects_the_verification_boundary() {
    let p = Pair::new("words");
    p.returns("elapsed", (u64::MAX, 2u64), u64::MAX - 2);
    p.rejects("elapsed", (0u64, 1u64));
}

#[test]
fn the_minimum_times_one_works_but_times_negative_one_traps() {
    let p = Pair::new("words");
    p.returns("product", (i64::MIN, 1i64), i64::MIN);
    p.rejects("product", (i64::MIN, -1i64));
    p.rejects("product", (-1i64, i64::MIN));
}
