use crate::{diagnostic, model, proof_error};

#[test]
fn primitive_remainder_matches_rust_on_positive_and_negative_divisors() {
    assert!(model(
        r#"#[contract] pub fn signs()->bool ensures { result }
        { -7i64 % -3 == -1 && 7i32 % -3 == 1 && (-7i128).rem_euclid(-3) == 2 }"#
    )
    .contains("signs"));
}

#[test]
fn incorrect_euclidean_assumption_is_rejected() {
    assert!(
        proof_error("#[contract] pub fn rem()->i64 ensures { result == 2 } { -7i64 % 3 }")
            .contains("Verification failed")
    );
}

#[test]
fn a_signed_minimum_remainder_traps_even_though_zero_would_fit() {
    assert!(model("#[contract] pub fn rem(x:i32)->i32 traps_if { x == i32::MIN } ensures { result == 0 } { x % -1 }").contains("rem"));
}

#[test]
fn wrong_claim_that_a_shift_checks_result_overflow_is_rejected() {
    assert!(proof_error(
        "#[contract] pub fn shift()->bool ensures { result } { 2u32.checked_shl(31).is_none() }"
    )
    .contains("Verification failed"));
}

#[test]
fn byte_cast_of_a_signed_word_keeps_the_low_byte() {
    assert!(
        model("#[contract] pub fn byte()->u32 ensures { result == 255 } { (-1i64) as u8 }")
            .contains("byte")
    );
}

#[test]
fn wrapping_math_discards_high_bits_at_each_operation() {
    assert!(model(
        r#"#[contract] pub fn wrap()->bool requires { true } ensures { result }
        { u64::MAX.wrapping_add(1) == 0 && 0u128.wrapping_sub(1) == u128::MAX
          && i128::MAX.wrapping_mul(2) == -2 && 8u32.wrapping_shr(33) == 4
          && 2u64.wrapping_shl(66) == 8 }"#
    )
    .contains("wrap"));
}

#[test]
fn saturating_math_clamps_to_the_correct_signed_bound() {
    assert!(model(
        r#"#[contract] pub fn capped()->bool requires { true } ensures { result }
        { i64::MIN.saturating_add(-1) == i64::MIN && i32::MAX.saturating_sub(-5) == i32::MAX
          && i128::MIN.saturating_mul(-2) == i128::MAX && 0u64.saturating_sub(1) == 0
          && u128::MAX.saturating_mul(2) == u128::MAX }"#
    )
    .contains("capped"));
}

#[test]
fn pow_and_checked_pow_distinguish_overflow_from_zero() {
    assert!(model(
        r#"#[contract] pub fn powers()->bool requires { true } ensures { result }
        { (-3i64).pow(3) == -27 && 0u32.pow(0) == 1 && 2u128.checked_pow(128).is_none()
          && 2u32.checked_pow(31).unwrap() == 2147483648 && 2u64.wrapping_pow(64) == 0
          && (-2i32).saturating_pow(33) == i32::MIN }"#
    )
    .contains("powers"));
}

#[test]
fn bitwise_not_respects_the_declared_width() {
    assert!(model(
        "#[contract] pub fn flip()->bool ensures { result } { !0i32 == -1 && !0u128 == u128::MAX }"
    )
    .contains("flip"));
}

#[test]
fn a_negative_amount_is_not_a_shift_count() {
    assert!(
        diagnostic("#[contract] pub fn bad(n:u64)->u64{n.wrapping_shl(-1)}").contains("outside")
    );
}

#[test]
fn a_dynamic_modular_power_has_a_bounded_proof_expression() {
    let s = "#[contract] pub fn power(n:i64,by:u32)->i64 requires {true} ensures { by != 0 || result == 1 } { n.wrapping_pow(by) }";
    assert!(model(s).contains("power"));
}

#[test]
fn an_unsigned_variable_exponent_keeps_its_zero_identity() {
    let src = "#[contract] pub fn power(n:u128,by:u32)->u128 requires {true} ensures { by != 0 || result == 1 } { n.wrapping_pow(by) }";
    assert!(model(src).contains("power"));
}

#[test]
fn an_unsigned_maximum_exponent_preserves_the_last_high_bit() {
    let src = "#[contract] pub fn power()->u128 ensures { result == u128::MAX } { u128::MAX.wrapping_pow(u32::MAX) }";
    assert!(model(src).contains("power"));
}

#[test]
fn the_prover_rejects_a_wrong_unsigned_wrapping_result() {
    let src = "#[contract] pub fn wrong()->u64 ensures { result == 1 } { u64::MAX.wrapping_pow(u32::MAX) }";
    assert!(proof_error(src).contains("Verification failed"));
}

#[test]
fn an_unsigned_wrap_can_return_zero_without_trapping() {
    let src = "#[contract] pub fn power()->u32 ensures { result == 0 } { 2u32.wrapping_pow(32) }";
    assert!(model(src).contains("power"));
}
