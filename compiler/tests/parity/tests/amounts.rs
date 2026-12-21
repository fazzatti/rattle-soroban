use super::{arithmetic::BOUNDS, Pair};

#[test]
fn credit_carries_across_both_limbs() {
    let p = Pair::new("amounts");
    p.returns("credit", (u64::MAX as i128, 1i128), 1i128 << 64);
    p.returns("credit", (i128::MAX - 1, 1i128), i128::MAX);
    p.rejects("credit", (i128::MAX, 1i128));
}

#[test]
fn debit_borrows_across_the_low_limb() {
    let p = Pair::new("amounts");
    p.returns("debit", (1i128 << 64, 1i128), u64::MAX as i128);
    p.returns("debit", (i128::MAX, i128::MAX), 0i128);
    p.rejects("debit", (1i128, 2i128));
    p.rejects("debit", (i128::MAX, -1i128));
}

#[test]
fn a_negative_balance_never_qualifies_as_a_credit() {
    let p = Pair::new("amounts");
    p.rejects("credit", (-1i128, 2i128));
    p.rejects("credit", (0i128, -1i128));
}

#[test]
fn unsigned_carries_do_not_lose_overflow_when_both_high_limbs_match() {
    let p = Pair::new("amounts");
    for a in BOUNDS.map(|x| x as u128) {
        for b in BOUNDS.map(|x| x as u128) {
            p.returns(
                "unsigned",
                (a, b),
                (a.checked_add(b), a.checked_sub(b), a.checked_mul(b)),
            );
        }
    }
}

#[test]
fn bitwise_masks_span_both_limbs() {
    let p = Pair::new("amounts");
    for a in BOUNDS {
        for by in [0u32, 1, 31, 32, 63, 64, 65, 127, 128, 129, u32::MAX] {
            let b = (a as u128).rotate_right(by) as i128;
            p.returns(
                "mask",
                (a, b, by),
                (a & b, a | b, a ^ b, a.wrapping_shl(by), a.wrapping_shr(by)),
            );
        }
    }
}

#[test]
fn high_to_low_shift_by_exactly_one_limb_and_invalid_counts() {
    let p = Pair::new("amounts");
    for a in BOUNDS.map(|x| x as u128) {
        for by in [0u32, 1, 31, 32, 63, 64, 65, 127, 128, 129, u32::MAX] {
            p.returns("magnitude", (a, by), (a.checked_shl(by), a.checked_shr(by)));
        }
    }
}

#[test]
fn multiplying_signed_token_amounts_preserves_carries_and_overflow_flags() {
    let p = Pair::new("amounts");
    for a in [
        i128::MIN,
        i128::MIN + 1,
        -(1 << 96),
        -(1 << 64),
        -3,
        -1,
        0,
        1,
        (1 << 64) - 1,
        1 << 64,
        i128::MAX,
    ] {
        for b in [
            i128::MIN,
            -1,
            0,
            1,
            2,
            3,
            (1 << 32) - 1,
            (1 << 64) - 1,
            1 << 64,
            i128::MAX,
        ] {
            p.returns(
                "scale",
                (a, b),
                (a.checked_mul(b), a.wrapping_mul(b), a.saturating_mul(b)),
            );
        }
    }
}

#[test]
fn a_negative_multiplier_to_an_odd_power_can_reach_the_exact_lower_bound() {
    let p = Pair::new("amounts");
    p.returns("compound", (-2i128, 127u32), (Some(i128::MIN), i128::MIN));
}

#[test]
fn large_exponents_use_all_128_output_bits() {
    let p = Pair::new("amounts");
    for a in [i128::MIN, -3, -1, 0, 1, 2, 3, 1 << 63, i128::MAX] {
        for by in [0u32, 1, 2, 3, 64, 127, 128, 129, (1 << 31) + 1, u32::MAX] {
            p.returns("compound", (a, by), (a.checked_pow(by), a.wrapping_pow(by)));
        }
    }
}

#[test]
fn unsigned_powers_retain_the_last_bit_before_overflow() {
    let p = Pair::new("amounts");
    for a in [0u128, 1, 2, 3, 17, (1 << 64) - 1, 1 << 64, u128::MAX] {
        for by in [0u32, 1, 2, 3, 63, 64, 127, 128, 129, 1 << 31, u32::MAX] {
            p.returns(
                "unsigned_power",
                (a, by),
                (a.checked_pow(by), a.wrapping_pow(by)),
            );
        }
    }
}

#[test]
fn a_product_which_overflows_only_in_the_final_addition_is_rejected() {
    // 2^128 = 3 * floor(2^128 / 3) + 1. Three times the next
    // integer fits in the cross-product but overflows when adding carry.
    let p = Pair::new("amounts");
    let a = u128::MAX / 3 + 1;
    p.returns(
        "unsigned",
        (a, 3u128),
        (Some(a + 3), Some(a - 3), None::<u128>),
    );
}

#[test]
fn the_signed_lower_bound_can_be_scaled_without_losing_the_sign_bit() {
    let p = Pair::new("amounts");
    p.returns(
        "scale",
        (-(1i128 << 96), 1i128 << 31),
        (Some(i128::MIN), i128::MIN, i128::MIN),
    );
}

#[test]
fn an_unsigned_amount_is_divided_without_losing_the_high_word() {
    let p = Pair::new("amounts");
    p.returns("quotient", (u128::MAX, 3u128), u128::MAX / 3);
}

#[test]
fn an_unsigned_amount_uses_the_full_width_remainder() {
    let p = Pair::new("amounts");
    p.returns("remainder", (u128::MAX, (1u128 << 64) + 1), 0u128);
}

#[test]
fn unsigned_division_by_zero_reports_the_same_vm_failure() {
    let p = Pair::new("amounts");
    p.rejects("quotient", (u128::MAX, 0u128));
}

#[test]
fn unsigned_remainder_by_zero_reports_the_same_vm_failure() {
    let p = Pair::new("amounts");
    p.rejects("remainder", (17u128, 0u128));
}
