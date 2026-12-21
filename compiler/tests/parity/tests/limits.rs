use crate::{arithmetic::BOUNDS, Pair};

#[test]
fn large_unsigned_wrapping_math() {
    let p = Pair::new("limits");
    for a in BOUNDS.map(|v| v as u128) {
        for b in [0u128, 1, 2, 3, 1 << 64, u128::MAX] {
            p.returns(
                "wraps",
                (a, b),
                (a.wrapping_add(b), a.wrapping_sub(b), a.wrapping_mul(b)),
            );
        }
    }
}

#[test]
fn signed_saturation_uses_the_direction_of_overflow() {
    let p = Pair::new("limits");
    for a in BOUNDS.map(|v| v as i64) {
        for b in [i64::MIN, -2, -1, 0, 1, 2, i64::MAX] {
            p.returns(
                "clamp",
                (a, b),
                (
                    a.saturating_add(b),
                    a.saturating_sub(b),
                    a.saturating_mul(b),
                ),
            );
        }
    }
}

#[test]
fn unsigned_saturation_clamps_underflow_at_zero() {
    let p = Pair::new("limits");
    for a in [0u32, 1, 2, 65536, u32::MAX] {
        for b in [0u32, 1, 2, 65536, u32::MAX] {
            p.returns(
                "capped",
                (a, b),
                (
                    a.saturating_add(b),
                    a.saturating_sub(b),
                    a.saturating_mul(b),
                ),
            );
        }
    }
}

#[test]
fn signed_overflow_returns_both_the_low_word_and_a_flag() {
    let p = Pair::new("limits");
    for a in [i32::MIN, -1, 0, 1, i32::MAX] {
        for b in [i32::MIN, -2, -1, 0, 1, 2, i32::MAX] {
            p.returns(
                "flags",
                (a, b),
                (
                    a.overflowing_add(b),
                    a.overflowing_sub(b),
                    a.overflowing_mul(b),
                ),
            );
        }
    }
}

#[test]
fn wrapping_shifts_mask_the_count_before_operating() {
    let p = Pair::new("limits");
    for a in [i32::MIN, -7, 0, 3, i32::MAX] {
        for by in [0u32, 1, 31, 32, 33, 63, 64, u32::MAX] {
            p.returns(
                "shifts",
                (a, by),
                (
                    a.wrapping_shl(by),
                    a.wrapping_shr(by),
                    a.overflowing_shl(by),
                    a.overflowing_shr(by),
                ),
            );
        }
    }
}

#[test]
fn a_power_of_zero_returns_one() {
    let p = Pair::new("limits");
    p.returns("pow", (0u32, 0u32), 1u32);
}

#[test]
fn the_last_power_does_not_square_the_base_again() {
    let p = Pair::new("limits");
    p.returns("pow", (u32::MAX, 1u32), u32::MAX);
}

#[test]
fn an_overflowing_ordinary_power_traps() {
    let p = Pair::new("limits");
    p.rejects("pow", (2u32, 32u32));
}

#[test]
fn checked_saturating_and_wrapping_powers_cover_even_and_odd_exponents() {
    let p = Pair::new("limits");
    for a in [i64::MIN, -3, -2, -1, 0, 1, 2, 3, i64::MAX] {
        for by in [0u32, 1, 2, 3, 31, 32, 63, 64, 65, 128, 1 << 31, u32::MAX] {
            p.returns(
                "power",
                (a, by),
                (a.checked_pow(by), a.wrapping_pow(by), a.saturating_pow(by)),
            );
        }
    }
}

#[test]
fn bitwise_complements_keep_only_the_declared_bits() {
    let p = Pair::new("limits");
    let a = 0xA51E38D1u32;
    let b = 0x2ECC14BAu32;
    p.returns("bits", (a, b), (a | b, a & b, a ^ b, !a));
}

#[test]
fn negative_and_euclidean_remainders_follow_rust_for_either_divisor_sign() {
    let p = Pair::new("limits");
    for a in [i32::MIN, -7, -1, 0, 1, 7, i32::MAX] {
        for b in [i32::MIN, -3, -1, 0, 1, 3, i32::MAX] {
            p.returns("rem", (a, b), (a.checked_rem(b), a.checked_rem_euclid(b)));
        }
    }
}

#[test]
fn unsigned_host_objects_keep_their_full_precision_during_powers() {
    let p = Pair::new("limits");
    for a in [
        0u64,
        1,
        2,
        3,
        17,
        u32::MAX as u64,
        1 << 32,
        (1 << 56) + 1,
        u64::MAX,
    ] {
        for by in [0u32, 1, 2, 3, 7, 31, 32, 63, 64, 65, 128, 1 << 31, u32::MAX] {
            p.returns(
                "unsigned_power",
                (a, by),
                (a.checked_pow(by), a.wrapping_pow(by), a.saturating_pow(by)),
            );
        }
    }
}

#[test]
fn signed_powers_truncate_and_saturate_in_the_correct_direction() {
    let p = Pair::new("limits");
    for a in [
        i32::MIN,
        -46341,
        -46340,
        -3,
        -2,
        -1,
        0,
        1,
        2,
        3,
        46340,
        i32::MAX,
    ] {
        for by in [0u32, 1, 2, 3, 7, 15, 16, 31, 32, 33, 1 << 31, u32::MAX] {
            p.returns(
                "signed_power",
                (a, by),
                (a.checked_pow(by), a.wrapping_pow(by), a.saturating_pow(by)),
            );
        }
    }
}
