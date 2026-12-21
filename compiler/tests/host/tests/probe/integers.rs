use crate::Guest;
use soroban_sdk::{Bytes, Duration, Timepoint, I256, U256};

#[test]
fn converting_between_host_objects_and_64_bit_words_preserves_sign() {
    let g = Guest::new();
    let a = g.call::<u64>("obj_from_u64", (u64::MAX,));
    assert_eq!(g.call::<u64>("obj_to_u64", (a,)), u64::MAX);
    let b = g.call::<i64>("obj_from_i64", (i64::MIN,));
    assert_eq!(g.call::<i64>("obj_to_i64", (b,)), i64::MIN);
}

#[test]
fn contract_time_values_keep_their_units_and_high_bits() {
    let g = Guest::new();
    let later = g.call::<Timepoint>("timepoint_obj_from_u64", (u64::MAX,));
    let duration = g.call::<Duration>("duration_obj_from_u64", (1u64 << 60,));
    assert_eq!(g.call::<u64>("timepoint_obj_to_u64", (later,)), u64::MAX);
    assert_eq!(
        g.call::<u64>("duration_obj_to_u64", (duration,)),
        1u64 << 60
    );
}

#[test]
fn the_high_half_of_an_i128_is_signed() {
    let g = Guest::new();
    let n = g.call::<i128>("obj_from_i128_pieces", (-9i64, 22u64));
    assert_eq!(n, (-9i128 << 64) + 22);
    assert_eq!(g.call::<i64>("obj_to_i128_hi64", (n,)), -9);
    assert_eq!(g.call::<u64>("obj_to_i128_lo64", (n,)), 22);
}

#[test]
fn the_high_half_of_a_u128_is_unsigned() {
    let g = Guest::new();
    let n = g.call::<u128>("obj_from_u128_pieces", (u64::MAX, 44u64));
    assert_eq!(n, ((u64::MAX as u128) << 64) + 44);
    assert_eq!(g.call::<u64>("obj_to_u128_hi64", (n,)), u64::MAX);
    assert_eq!(g.call::<u64>("obj_to_u128_lo64", (n,)), 44);
}

#[test]
fn unsigned_limbs_and_bytes_use_the_same_big_endian_order() {
    let g = Guest::new();
    let n = g.call::<U256>("obj_from_u256_pieces", (u64::MAX, 15u64, 9u64, 12u64));
    let bytes = g.call::<Bytes>("u256_val_to_be_bytes", (&n,));
    assert_eq!(bytes, n.to_be_bytes());
    let v = g.call::<U256>("u256_val_from_be_bytes", (bytes,));
    assert_eq!(g.call::<u64>("obj_to_u256_hi_hi", (&v,)), u64::MAX);
    assert_eq!(g.call::<u64>("obj_to_u256_hi_lo", (&v,)), 15);
    assert_eq!(g.call::<u64>("obj_to_u256_lo_hi", (&v,)), 9);
    assert_eq!(g.call::<u64>("obj_to_u256_lo_lo", (&v,)), 12);
}

#[test]
fn a_negative_wide_integer_uses_a_signed_first_limb() {
    let g = Guest::new();
    let n = g.call::<I256>("obj_from_i256_pieces", (-7i64, 10u64, 9u64, 11u64));
    let bytes = g.call::<Bytes>("i256_val_to_be_bytes", (&n,));
    assert_eq!(bytes, n.to_be_bytes());
    let v = g.call::<I256>("i256_val_from_be_bytes", (bytes,));
    assert_eq!(g.call::<i64>("obj_to_i256_hi_hi", (&v,)), -7);
    assert_eq!(g.call::<u64>("obj_to_i256_hi_lo", (&v,)), 10);
    assert_eq!(g.call::<u64>("obj_to_i256_lo_hi", (&v,)), 9);
    assert_eq!(g.call::<u64>("obj_to_i256_lo_lo", (&v,)), 11);
}

#[test]
fn unsigned_arithmetic_and_shifts_run_on_the_host() {
    let g = Guest::new();
    let n = |word| U256::from_u32(&g.env, word);
    assert_eq!(g.call::<U256>("u256_add", (n(7), n(4))), n(11));
    assert_eq!(g.call::<U256>("u256_sub", (n(7), n(4))), n(3));
    assert_eq!(g.call::<U256>("u256_mul", (n(7), n(4))), n(28));
    assert_eq!(g.call::<U256>("u256_div", (n(7), n(4))), n(1));
    assert_eq!(g.call::<U256>("u256_rem_euclid", (n(7), n(4))), n(3));
    assert_eq!(g.call::<U256>("u256_pow", (n(7), 3u32)), n(343));
    assert_eq!(g.call::<U256>("u256_shl", (n(7), 5u32)), n(224));
    assert_eq!(g.call::<U256>("u256_shr", (n(7), 2u32)), n(1));
}

#[test]
fn negative_operands_use_arithmetic_shift_and_euclidean_remainder() {
    let g = Guest::new();
    let n = |word| I256::from_i32(&g.env, word);
    assert_eq!(g.call::<I256>("i256_add", (n(-7), n(4))), n(-3));
    assert_eq!(g.call::<I256>("i256_sub", (n(-7), n(4))), n(-11));
    assert_eq!(g.call::<I256>("i256_mul", (n(-7), n(4))), n(-28));
    assert_eq!(g.call::<I256>("i256_div", (n(-7), n(4))), n(-1));
    assert_eq!(g.call::<I256>("i256_rem_euclid", (n(-7), n(4))), n(1));
    assert_eq!(g.call::<I256>("i256_pow", (n(-7), 3u32)), n(-343));
    assert_eq!(g.call::<I256>("i256_shl", (n(-7), 5u32)), n(-224));
    assert_eq!(g.call::<I256>("i256_shr", (n(-7), 2u32)), n(-2));
}

#[test]
fn a_checked_unsigned_call_returns_void_instead_of_wrapping() {
    let g = Guest::new();
    let n = |word| U256::from_u32(&g.env, word);
    assert_eq!(
        g.call::<Option<U256>>("u256_checked_add", (n(7), n(4))),
        Some(n(11))
    );
    assert_eq!(
        g.call::<Option<U256>>("u256_checked_sub", (n(4), n(7))),
        None
    );
    assert_eq!(
        g.call::<Option<U256>>("u256_checked_mul", (n(7), n(4))),
        Some(n(28))
    );
    assert_eq!(
        g.call::<Option<U256>>("u256_checked_pow", (n(2), 256u32)),
        None
    );
}

#[test]
fn a_checked_signed_call_preserves_negative_values_and_reports_overflow() {
    let g = Guest::new();
    let n = |word| I256::from_i32(&g.env, word);
    assert_eq!(
        g.call::<Option<I256>>("i256_checked_add", (n(-7), n(4))),
        Some(n(-3))
    );
    assert_eq!(
        g.call::<Option<I256>>("i256_checked_sub", (n(-7), n(4))),
        Some(n(-11))
    );
    assert_eq!(
        g.call::<Option<I256>>("i256_checked_mul", (n(-7), n(4))),
        Some(n(-28))
    );
    assert_eq!(
        g.call::<Option<I256>>("i256_checked_pow", (n(2), 255u32)),
        None
    );
}
