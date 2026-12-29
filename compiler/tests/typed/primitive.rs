use crate::{diagnostic, model, proof_error};

#[test]
fn carry_products_have_exact_high_and_low_halves() {
    // a * MAX + a = a * 2^width. Adding MAX fills the low half.
    for ty in ["u32", "u64", "u128"] {
        let source = format!(
            r#"#[contract] pub fn pair(a:{ty})->({ty},{ty})
                ensures{{result.0=={ty}::MAX && result.1==a}}
            {{a.carrying_mul_add({ty}::MAX,a,{ty}::MAX)}}"#
        );
        model(&source);
        assert!(!proof_error(&source.replace("result.0==", "result.0!=")).is_empty());
        model(&format!(
            r#"#[contract] pub fn scalar(a:{ty})->bool ensures{{result}} {{
                let (low,high)=a.carrying_mul({ty}::MAX,a);
                low==0 && high==a
            }}"#
        ));
    }
}

#[test]
fn carrying_product_arguments_run_once_in_order_before_either_half_is_used() {
    model(
        r#"#[contract] pub fn capture()->bool ensures{result}{
            let mut order=0u32;
            let (lo,hi)=({order=order*10+1; 255u8}).carrying_mul_add(
                {order=order*10+2; 255u8},
                {order=order*10+3; 254u8},
                {order=order*10+4; 255u8}
            );
            order==1234 && lo==254 && hi==255
        }"#,
    );
    model(
        r#"#[contract] pub fn split(n:u32)->u32 traps_if{n==0} ensures{result==0} {
            let (low,_)=0u32.carrying_mul_add(0,0,0u32/n);
            low
        }"#,
    );
}

#[test]
fn carrying_products_require_the_stable_unsigned_signature() {
    // signed_bigint_helpers is still nightly-only in Rust 1.96.
    for call in [
        "i32::MIN.carrying_mul(1,2)",
        "i128::MAX.carrying_mul_add(1,2,3)",
        "1u32.carrying_mul(1)",
        "1u32.carrying_mul_add(1,2)",
        "1u32.carrying_mul(2u64,3)",
    ] {
        let error = diagnostic(&format!("#[contract] pub fn run(){{let _={call};}}"));
        assert!(
            error.contains("carrying_mul") || error.contains("expected"),
            "{call}: {error}"
        );
    }
}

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

#[test]
fn boolean_conversions_and_associated_functions_use_rust_values() {
    model(
        r#"#[contract] pub fn cast(flag:bool)->(u32,i128,u32)
        ensures { result.0 == if flag { 1u32 } else { 0u32 } }
        ensures { result.1 == if flag { 1i128 } else { 0i128 } }
        ensures { result.2 == result.0 }
        { (u32::from(flag), flag as i128, flag as u8) }"#,
    );
    model("#[contract] pub fn sum(x:u64)->Option<u64> ensures { result.is_none() == (x == u64::MAX) } { u64::checked_add(x,1) }");
}

#[test]
fn literal_radix_failures_remain_local_conversion_errors() {
    model(
        r#"#[contract] pub fn test()->bool ensures { result }
        { u128::from_str_radix("no", 10).is_err() &&
          u32::from_str_radix("fffffffff", 16).ok().is_none() &&
          i64::from_str_radix("-80",16).unwrap() == -128 }"#,
    );
    for radix in [1, 37] {
        let err = diagnostic(&format!(
            r#"#[contract] pub fn test()->i64 {{ i64::from_str_radix("8",{radix}).unwrap() }}"#
        ));
        assert!(err.contains("2..=36"), "{err}");
    }
    assert!(diagnostic(
        "#[contract] pub fn test(x:String)->u32 { u32::from_str_radix(x,10).unwrap() }"
    )
    .contains("string literal"));
}

#[test]
fn unsupported_mixed_arithmetic_is_not_silently_coerced() {
    for expr in [
        "1u32.unknown_add_signed(1)",
        "1i64.strict_add_unsigned(1i64)",
        "1u32.wrapping_add_signed(1u32)",
        "1u64.saturating_neg()",
        "1u64.unsigned_abs()",
        "1u32.checked_isqrt()",
    ] {
        diagnostic(&format!("#[contract] pub fn test() {{ let x={expr}; }}"));
    }
}

#[test]
fn primitive_bounds_propagate_from_the_actual_operands() {
    model(
        r#"#[contract] pub fn limit(x:i64, lower:i64, upper:i64)->i64
        traps_if { lower > upper }
        ensures { result >= lower && result <= upper }
        { x.clamp(lower,upper) }"#,
    );
    model("#[contract] pub fn root(n:u32)->u32 ensures { result * result <= n } { n.isqrt() }");
    model("#[contract] pub fn log()->u32 ensures { result == 38 } { u128::MAX.ilog10() }");
    assert!(proof_error(
        "#[contract] pub fn root()->u32 ensures { result == 11 } { 120u32.isqrt() }"
    )
    .contains("Verification failed"));
}

#[test]
fn fixed_base_logs_keep_the_signed_domain_in_proofs() {
    model("#[contract] pub fn checked(x:i32)->Option<u32> ensures { result.is_none() == (x <= 0) } { x.checked_ilog10() }");
    model("#[contract] pub fn log(x:i32)->u32 traps_if { x <= 0 } ensures { result <= 9 } { x.ilog(10) }");
    assert!(
        proof_error("#[contract] pub fn wrong()->u32 ensures {result==1} {100u32.ilog(10)}")
            .contains("Verification failed")
    );
}

#[test]
fn the_byte_model_accounts_for_endianness_and_signed_truncation() {
    model("#[contract] pub fn decode()->i32 ensures { result == -128 } { i32::from_be_bytes([255,255,255,128]) }");
    model("#[contract] pub fn read()->u32 ensures { result == 52 } { 0x12345678u32.to_be_bytes().get(1).unwrap() }");
    model("#[contract] pub fn value()->u64 ensures { result == 7 } { u64::from_ne_bytes(7u64.to_le_bytes()) }");
    assert!(
        diagnostic("#[contract] pub fn fail()->u32 { u32::from_le_bytes([255,0]) }")
            .contains("BytesN")
    );
}

#[test]
fn mixed_products_share_the_upper_limb_independently_of_method_order() {
    // A scalar product needs only the low half. The separate carrying
    // operation also needs the upper limb of a full 64-bit product.
    let ordinary = r#"#[contract] pub fn price(n:u128)->u128
        ensures {result==n.wrapping_mul(n)}
        {n.wrapping_mul(n)}"#;
    for ty in ["u64", "u128"] {
        let carried = format!(
            r#"#[contract] pub fn wide(a:{ty})->({ty},{ty})
             ensures {{result.0=={ty}::MAX && result.1==a}}
             {{a.carrying_mul_add({ty}::MAX,a,{ty}::MAX)}}"#
        );
        for source in [
            format!("{ordinary}\n{carried}"),
            format!("{carried}\n{ordinary}"),
        ] {
            model(&source);
            let failure = proof_error(&source.replace("result.1==a", "result.1!=a"));
            assert!(failure.contains("ensures"), "{failure}");
        }
    }
}
