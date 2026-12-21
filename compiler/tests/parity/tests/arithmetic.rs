use crate::Pair;

#[test]
fn signed_remainder_follows_the_dividend() {
    let p = Pair::new("arithmetic");
    p.returns("remainder", (-7i64, 3i64), -1i64);
}

#[test]
fn narrowing_cast_retains_low_bits() {
    let p = Pair::new("arithmetic");
    p.returns("low", (1u64 << 32,), 0u32);
}

#[test]
fn checked_left_shift_can_discard_bits() {
    let p = Pair::new("arithmetic");
    p.returns("shift", (2u32, 31u32), Some(0u32));
}

#[test]
fn euclidean_remainder_can_differ_from_percent() {
    let p = Pair::new("arithmetic");
    p.returns("euclid", (-7i64, -3i64), 2i64);
    p.returns("remainder", (-7i64, -3i64), -1i64);
}

#[test]
fn minimum_remainder_by_minus_one_traps() {
    let p = Pair::new("arithmetic");
    p.rejects("remainder", (i64::MIN, -1i64));
}

#[test]
fn euclidean_remainder_checks_the_minimum_exception() {
    let p = Pair::new("arithmetic");
    p.rejects("euclid", (i64::MIN, -1i64));
}

#[test]
fn zero_divisor_cannot_succeed() {
    let p = Pair::new("arithmetic");
    p.rejects("div32", (8i32, 0i32));
}

#[test]
fn signed_division_truncates_toward_zero() {
    let p = Pair::new("arithmetic");
    p.returns("div32", (7i32, -3i32), -2i32);
}

#[test]
fn minimum_division_by_minus_one_traps() {
    let p = Pair::new("arithmetic");
    p.rejects("div32", (i32::MIN, -1i32));
}

#[test]
fn ordinary_addition_enforces_the_release_overflow_profile() {
    let p = Pair::new("arithmetic");
    p.returns("add64", (u64::MAX, 0u64), u64::MAX);
    p.rejects("add64", (u64::MAX, 1u64));
}

// Boundary sweeps exercise tagged immediate values, host objects, the sign
// bit, each limb edge, and the representation transitions on either side.
pub(super) const BOUNDS: [i128; 21] = [
    i128::MIN,
    i128::MIN + 1,
    -1i128 << 100,
    -(1i128 << 64),
    i64::MIN as i128,
    -(1i128 << 55) - 1,
    -1i128 << 55,
    i32::MIN as i128,
    -7,
    -1,
    0,
    1,
    2,
    3,
    i32::MAX as i128,
    u32::MAX as i128,
    1i128 << 55,
    i64::MAX as i128,
    u64::MAX as i128,
    1i128 << 64,
    i128::MAX,
];

#[test]
fn every_signed_cast_keeps_the_rust_bit_pattern() {
    let p = Pair::new("arithmetic");
    for a in BOUNDS {
        p.returns(
            "signed",
            (a,),
            (a as u32, a as i32, a as u64, a as i64, a as u128),
        );
    }
}

#[test]
fn negative_values_sign_extend_before_unsigned_widening() {
    let p = Pair::new("arithmetic");
    for a in [i32::MIN, -7, -1, 0, 1, i32::MAX] {
        p.returns("widen", (a,), (a as u32, a as u64, a as u128, a as i128));
    }
}

#[test]
fn unsigned_to_signed_cast_reinterprets_the_top_bit() {
    let p = Pair::new("arithmetic");
    for a in BOUNDS.map(|n| n as u128) {
        p.returns("unsigned", (a,), (a as i32, a as i64, a as i128, a as u64));
    }
}

#[test]
fn signed_shifts_check_only_the_count() {
    let p = Pair::new("arithmetic");
    for a in BOUNDS {
        for by in [0u32, 1, 31, 32, 63, 64, 65, 126, 127, 128, 129, u32::MAX] {
            p.returns("shifts", (a, by), (a.checked_shl(by), a.checked_shr(by)));
        }
    }
}

#[test]
fn checked_remainders_at_all_sign_and_limb_boundaries() {
    let p = Pair::new("arithmetic");
    for a in BOUNDS {
        for b in BOUNDS {
            p.returns("rem128", (a, b), a.checked_rem(b));
        }
    }
}

#[test]
fn checked_arithmetic_across_all_signed_limb_boundaries() {
    let p = Pair::new("arithmetic");
    for a in BOUNDS {
        for b in BOUNDS {
            p.returns(
                "checked",
                (a, b),
                (
                    a.checked_add(b),
                    a.checked_sub(b),
                    a.checked_mul(b),
                    a.checked_div(b),
                ),
            );
        }
    }
}
