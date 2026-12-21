use crate::{model, proof_error};

#[test]
fn negative_literals_are_signed_in_the_theorem() {
    let s = r#"#[contract] pub fn delta()->i64 ensures { result == -3 } { -3 }"#;
    assert!(model(s).contains("(pos 0 -ℤ pos 3)"));
}

#[test]
fn subtraction_requires_a_proof_of_unsigned_order() {
    let s = r#"#[contract] pub fn withdraw(a:u64, b:u64)->u64
        requires { b<=a }
        ensures { result==a-b }
        { a-b }"#;
    assert!(model(s).contains("v1 ≤ v0"));
}

#[test]
fn signed_division_truncates_towards_zero() {
    let s = r#"#[contract] pub fn delta()->i128 ensures { result == -2 } { -7i128/3 }"#;
    assert!(model(s).contains("delta"));
}

#[test]
fn signed_remainder_can_be_negative() {
    let s = r#"#[contract] pub fn rem()->i64 ensures { result == -1 } { -7i64 % 3 }"#;
    assert!(model(s).contains("rem"));
}

#[test]
fn checked_i128_add_returns_none_when_the_result_is_too_large() {
    let s = r#"#[contract] pub fn credit(a:i128)->Option<i128>
        requires { true }
        ensures { result.is_none() == (a == i128::MAX) }
        ensures { result.is_none() || result.unwrap() == a + 1 }
        { a.checked_add(1) }"#;
    assert!(model(s).contains("credit"));
}

#[test]
fn checked_subtract_can_recover_from_a_negative_unsigned_result() {
    let s = r#"#[contract] pub fn debit(a:u64)->u64
        requires { true } ensures { result == (if a==0 {0} else {a-1}) }
        { a.checked_sub(1).unwrap_or(0) }"#;
    assert!(model(s).contains("debit"));
}

#[test]
fn wide_checked_multiply_is_none_on_overflow() {
    let s = r#"#[contract] pub fn price()->bool
        ensures { result }
        { U256::max_value().checked_mul(2).is_none() }"#;
    assert!(model(s).contains("price"));
}

#[test]
fn checked_division_includes_the_signed_minimum_exception() {
    let s = r#"#[contract] pub fn scale()->bool
        ensures { result }
        { I256::min_value().checked_div(-1).is_none() && I256::MAX.checked_rem_euclid(0).is_none() }"#;
    assert!(model(s).contains("scale"));
}

#[test]
fn checked_shift_rejects_counts_at_the_width() {
    let s = r#"#[contract] pub fn scale()->bool ensures { result }
        { 1u32.checked_shl(32).is_none() && 1u64.checked_shr(64).is_none() }"#;
    assert!(model(s).contains("scale"));
}

#[test]
fn unsigned_wide_values_can_be_narrowed_without_truncation() {
    let s = r#"#[contract] pub fn narrow(x:u128)->u128
        ensures { result == x }
        { U256::from_u128(x).to_u128().unwrap() }"#;
    assert!(model(s).contains("narrow"));
}

#[test]
fn signed_wide_values_can_be_narrowed_without_truncation() {
    let s = r#"#[contract] pub fn narrow(x:i128)->i128
        ensures { result == x }
        { I256::from_i128(x).to_i128().unwrap() }"#;
    assert!(model(s).contains("narrow"));
}

#[test]
fn arithmetic_methods_use_checked_numeric_operators() {
    let s = r#"#[contract] pub fn calc(x:u32)->u32
        ensures { result == x }
        { x.add(2).sub(2).mul(1).div(1).rem_euclid(u32::MAX) }"#;
    assert!(model(s).contains("calc"));
}

#[test]
fn arithmetic_shifts_sign_extend_the_result() {
    let s = r#"#[contract] pub fn negative()->i64
        ensures { result == -4 }
        { let mut x = -8i64; x>>=1; x }"#;
    assert!(model(s).contains("negative"));
}

#[test]
fn logical_shift_and_masks_keep_unsigned_bits() {
    let s = r#"#[contract] pub fn mask()->u32
        ensures { result == 5 }
        { let mut x=3; x <<= 1; ((x | 8) & 7) ^ 3 }"#;
    assert!(model(s).contains("mask"));
}

#[test]
fn the_unsigned_right_shift_does_not_copy_the_sign() {
    let s = r#"#[contract] pub fn half()->u64
        ensures { result == 1 }
        { 1u64.shl(63).shr(63) }"#;
    assert!(model(s).contains("half"));
}

#[test]
fn a_primitive_cast_is_total_and_keeps_low_bits() {
    let s = r#"#[contract] pub fn narrow(x:u128)->u32
        requires { true }
        ensures { (result as u128) == x % 4294967296u128 }
        { x as u32 }"#;
    assert!(model(s).contains("narrow"));
}

#[test]
fn a_signed_cast_reinterprets_the_top_bit() {
    let s = r#"#[contract] pub fn signed()->i32 ensures { result == -1 } { u32::MAX as i32 }"#;
    assert!(model(s).contains("signed"));
}

#[test]
fn a_checked_wide_conversion_can_still_fail() {
    let s = r#"#[contract] pub fn narrow(x:U256)->u128 requires {true} {x as u128}"#;
    assert!(proof_error(s).contains("under the stated preconditions"));
}

#[test]
fn wide_integer_constructors_and_serialization_compile_to_native_hosts() {
    let s = r#"#[contract] pub fn roundtrip(n:u64)->(U256,I256)
        reads {}
        { let unsigned = U256::from_parts(0,0,0,n);
          let signed = I256::from_parts(-1,0,0,n);
          (U256::from_be_bytes(unsigned.to_be_bytes()), I256::from_be_bytes(signed.to_be_bytes())) }"#;
    assert!(model(s).contains("roundtrip"));
}

#[test]
fn checked_powers_are_optional_in_both_signed_and_unsigned_forms() {
    let s = r#"#[contract] pub fn powers(x:I256, y:U256)->(I256,U256,Option<I256>,Option<U256>)
        reads {}
        { (x.pow(2), y.pow(3), x.checked_pow(4), y.checked_pow(5)) }"#;
    assert!(model(s).contains("powers"));
}

#[test]
fn the_sdk_time_constructors_preserve_all_seconds() {
    let s = r#"#[contract] pub fn epoch(x:u64)->(u64,u64)
        ensures { result.0==x && result.1==x }
        { (Timepoint::from_unix(x).to_unix(), Duration::from_seconds(x).to_seconds()) }"#;
    assert!(model(s).contains("epoch"));
}

#[test]
fn integer_references_pass_through_the_same_numeric_abi() {
    let s = r#"#[contract] pub fn ratio(n:u32)->u64
        ensures { result == (n as u64) }
        { let a = u64::from(&n); a.clone() }"#;
    assert!(model(s).contains("ratio"));
}

#[test]
fn compact_numeric_casts_do_not_change_the_value() {
    let s = r#"#[contract] pub fn signed(n:u32)->i64
        ensures { result == n as i64 }
        { (n as u32) as i64 }"#;
    assert!(model(s).contains("signed"));
}

#[test]
fn checked_division_by_zero_is_none_at_small_widths() {
    let s = r#"#[contract] pub fn divide(x:i32)->bool
        ensures { result }
        { x.checked_div(0).is_none() }"#;
    assert!(model(s).contains("divide"));
}

#[test]
fn time_can_also_be_observed_in_seconds() {
    let s = r#"#[contract] pub fn observe(t:Timepoint,d:Duration)->(u64,u64)
        ensures { result.0==t.to_unix() && result.1==d.to_seconds() }
        { (t.as_secs(),d.to_u64()) }"#;
    assert!(model(s).contains("observe"));
}

#[test]
fn many_conditions_keep_the_smt_postcondition_without_exponential_expansion() {
    let s = r#"#[contract] pub fn sum(a:bool,b:bool,c:bool,d:bool)->u32
        ensures { result == (if a{1}else{0}) + (if b{1}else{0}) + (if c{1}else{0}) + (if d{1}else{0}) }
        { (if a{1}else{0}) + (if b{1}else{0}) + (if c{1}else{0}) + (if d{1}else{0}) }"#;
    let r = model(s);
    assert!(r.contains("sum"));
    assert!(!r.contains("path_"));
}
