use super::Pair;
use soroban_sdk::{I256, U256};

#[test]
fn signed_quotient_truncates_and_remainder_is_euclidean() {
    let p = Pair::new("wide");
    let n = |v| I256::from_i32(p.env(), v);
    p.returns(
        "signed",
        (n(-7), n(3)),
        (n(-4), n(-10), n(-21), n(-2), n(2)),
    );
}

#[test]
fn unsigned_quotient_keeps_the_integral_part() {
    let p = Pair::new("wide");
    let n = |v| U256::from_u32(p.env(), v);
    p.returns("unsigned", (n(7), n(3)), (n(10), n(4), n(21), n(2), n(1)));
}

#[test]
fn signed_checked_minimum_over_minus_one() {
    let p = Pair::new("wide");
    let min = I256::min_value(p.env());
    let neg = I256::from_i32(p.env(), -1);
    let none = None::<I256>;
    p.returns(
        "signed_checked",
        (&min, &neg),
        (
            none.clone(),
            Some(min.sub(&neg)),
            none.clone(),
            none.clone(),
            none,
        ),
    );
}

#[test]
fn signed_checked_products_on_each_limb() {
    let p = Pair::new("wide");
    let e = p.env();
    let a = I256::from_parts(e, -4, 0, 1, 1);
    for b in [
        I256::from_i32(e, 0),
        I256::from_i32(e, -3),
        I256::max_value(e),
    ] {
        p.returns(
            "signed_checked",
            (&a, &b),
            (
                a.checked_add(&b),
                a.checked_sub(&b),
                a.checked_mul(&b),
                a.checked_div(&b),
                a.checked_rem_euclid(&b),
            ),
        );
    }
}

#[test]
fn unsigned_checked_products_on_each_limb() {
    let p = Pair::new("wide");
    let e = p.env();
    let a = U256::from_parts(e, 1, 0, 0, 1);
    for b in [
        U256::from_u32(e, 0),
        U256::from_u32(e, 7),
        U256::max_value(e),
    ] {
        p.returns(
            "unsigned_checked",
            (&a, &b),
            (
                a.checked_add(&b),
                a.checked_sub(&b),
                a.checked_mul(&b),
                a.checked_div(&b),
                a.checked_rem_euclid(&b),
            ),
        );
    }
}

#[test]
fn signed_shift_extends_the_sign_bit() {
    let p = Pair::new("wide");
    let n = |v| I256::from_i32(p.env(), v);
    p.returns("signed_scale", (n(-7), 3u32), (n(-56), n(-1), n(-343)));
}

#[test]
fn unsigned_shift_extends_with_zero() {
    let p = Pair::new("wide");
    let n = |v| U256::from_u32(p.env(), v);
    p.returns("unsigned_scale", (n(9), 3u32), (n(72), n(1), n(729)));
}

#[test]
fn signed_shift_count_at_and_beyond_256() {
    let p = Pair::new("wide");
    let a = I256::from_i32(p.env(), -2);
    for n in [0, 1, 127, 128, 255, 256, 257] {
        p.returns(
            "signed_option",
            (&a, n),
            (a.checked_shl(n), a.checked_shr(n), a.checked_pow(n)),
        );
    }
}

#[test]
fn unsigned_shift_count_at_and_beyond_256() {
    let p = Pair::new("wide");
    let a = U256::from_u32(p.env(), 2);
    for n in [0, 1, 127, 128, 255, 256, 257] {
        p.returns(
            "unsigned_option",
            (&a, n),
            (a.checked_shl(n), a.checked_shr(n), a.checked_pow(n)),
        );
    }
}

#[test]
fn signed_words_are_in_big_endian_order() {
    let p = Pair::new("wide");
    let e = p.env();
    p.returns(
        "signed_words",
        (i128::MIN,),
        (
            I256::from_i128(e, i128::MIN),
            I256::from_i32(e, -8),
            I256::from_parts(e, -3, 5, 7, 9),
            I256::min_value(e),
            I256::max_value(e),
        ),
    );
}

#[test]
fn unsigned_words_are_in_big_endian_order() {
    let p = Pair::new("wide");
    let e = p.env();
    p.returns(
        "unsigned_words",
        (u128::MAX,),
        (
            U256::from_u128(e, u128::MAX),
            U256::from_u32(e, 8),
            U256::from_parts(e, 3, 5, 7, 9),
            U256::min_value(e),
            U256::max_value(e),
        ),
    );
}

#[test]
fn negative_values_round_trip_with_or_without_narrowing() {
    let p = Pair::new("wide");
    let e = p.env();
    for x in [
        I256::min_value(e),
        I256::from_i128(e, i128::MIN),
        I256::from_i32(e, -7),
    ] {
        p.returns("signed_bytes", (&x,), (&x, x.to_i128()));
    }
}

#[test]
fn high_bits_prevent_unsigned_narrowing() {
    let p = Pair::new("wide");
    let e = p.env();
    for x in [
        U256::max_value(e),
        U256::from_u128(e, u128::MAX),
        U256::from_u32(e, 7),
    ] {
        p.returns("unsigned_bytes", (&x,), (&x, x.to_u128()));
    }
}

#[test]
fn signed_value_views_preserve_the_host_value() {
    let p = Pair::new("wide");
    let x = I256::min_value(p.env());
    p.returns("signed_value", (&x,), (100u32, &x, &x, &x));
}

#[test]
fn unsigned_value_views_preserve_the_host_value() {
    let p = Pair::new("wide");
    let x = U256::max_value(p.env());
    p.returns("unsigned_value", (&x,), (100u32, &x, &x, &x));
}

#[test]
fn a_zero_divisor_in_a_wide_signed_operation_preserves_the_host_error() {
    let p = Pair::new("wide");
    let e = p.env();
    p.rejects("signed", (I256::from_i32(e, 7), I256::from_i32(e, 0)));
}

#[test]
fn a_zero_divisor_in_a_wide_unsigned_operation_preserves_the_host_error() {
    let p = Pair::new("wide");
    let e = p.env();
    p.rejects("unsigned", (U256::from_u32(e, 7), U256::from_u32(e, 0)));
}

#[test]
fn invalid_wide_signed_shifts_preserve_the_host_error() {
    let p = Pair::new("wide");
    p.rejects("signed_scale", (I256::from_i32(p.env(), -1), 256u32));
}

#[test]
fn invalid_wide_unsigned_shifts_preserve_the_host_error() {
    let p = Pair::new("wide");
    p.rejects("unsigned_scale", (U256::from_u32(p.env(), 1), u32::MAX));
}
