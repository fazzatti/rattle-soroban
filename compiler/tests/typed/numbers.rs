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

#[test]
fn unsigned_quotient_hypotheses_bound_each_floor_without_assuming_equality() {
    let source = model(
        r#"#[contract]pub fn run(a:u32,b:u32)->u32 ensures{result==(a+b)/2}{
        let small=a.min(b);
        let large=a.max(b);
        small+(large-small)/2
    }"#,
    );
    assert!(
        source.contains("claim_run_0_path_0") && source.contains("claim_run_0_path_1"),
        "{source}"
    );
    assert!(
        source.contains(" * 2) ≤ ") && source.contains(" * 2) + 1)"),
        "{source}"
    );
    assert!(proof_error(
        r#"#[contract]pub fn run(a:u32,b:u32)->u32 ensures{result==(a+b)/2}{
        let small=a.min(b);
        let large=a.max(b);
        large-(large-small)/2
    }"#
    )
    .contains("run"));
    let signed = model(r#"#[contract]pub fn run(a:i32)->i32 ensures{result==a/2}{a/2}"#);
    assert!(!signed.contains(" * 2)"), "{signed}");
    let dynamic = model(
        r#"#[contract]pub fn run(n:u32,d:u32)->u32
        traps_if{d==0} requires{d>0} ensures{result==n/d}{n/d}"#,
    );
    assert!(!dynamic.contains(" * "), "{dynamic}");
}

#[test]
fn saturating_bounds_stay_in_the_mathematical_model() {
    for ty in ["i32", "u32", "i64", "u64", "i128", "u128"] {
        for (method, op) in [("add", "+"), ("sub", "-")] {
            let contract = format!(
                r#"#[contract] pub fn bound(a:{ty},b:{ty})->{ty}
                ensures {{ (a {op} b >= {ty}::MAX && result == {ty}::MAX)
                        || (a {op} b <= {ty}::MIN && result == {ty}::MIN)
                        || result == a {op} b }}
                {{ a.saturating_{method}(b) }}"#
            );
            model(&contract);
        }
    }
    let false_law = r#"#[contract] pub fn unclamped(a:u32)->u32
        ensures { result == a * 2 } { a.saturating_mul(2) }"#;
    assert!(proof_error(false_law).contains("unclamped"));
}

#[test]
fn multiplication_and_power_saturate_without_repeating_operands() {
    let s = r#"#[contract] pub fn once()->bool ensures {result}
    {
        let mut hits=0u32;
        let x={hits+=1; i128::MIN}.saturating_mul({hits+=2; -1i128});
        let y={hits+=4; -3i64}.saturating_pow({hits+=8; 41u32});
        let z=4u128.saturating_mul({hits+=16; 3u128});
        hits==31 && x==i128::MAX && y==i64::MIN && z==12
    }"#;
    model(s);
}

#[test]
fn closed_saturating_arithmetic_handles_the_full_unsigned_product() {
    let s = r#"
    const HIGH:u128 = u128::MAX.saturating_mul(u128::MAX);
    const LOW:i128 = i128::MIN.saturating_sub(1);
    const TOP:i32 = i32::MAX.saturating_add(1);
    const ZERO:u32 = 1u32.saturating_sub(5);
    #[contract] pub fn bounds()->bool ensures {result} {
        HIGH==u128::MAX && LOW==i128::MIN && TOP==i32::MAX && ZERO==0
    }"#;
    model(s);
}

#[test]
fn rotations_mask_counts_and_evaluate_the_receiver_first() {
    model(
        r#"#[contract] pub fn turns()->bool ensures { result } {
        let mut k=2u32;
        let a={k+=1; 1u128}.rotate_right({k*=2; k+58});
        k==6 && a==(1u128<<64)
        && (-8i64).rotate_left(64)==-8
        && (0x80u8).rotate_right(u32::MAX)==1
        && (-2i16).rotate_left(15)==32767
    }"#,
    );
    let bad = r#"#[contract] pub fn rotate(n:u32)->u32 ensures {result==0}
        { 1u32.rotate_left(n) }"#;
    assert!(proof_error(bad).contains("rotate"));
}

#[test]
fn distances_and_midpoints_do_not_overflow_at_the_endpoints() {
    model(
        r#"#[contract] pub fn edges()->bool ensures { result } {
        i128::MIN.abs_diff(i128::MAX)==u128::MAX
        && i64::MAX.abs_diff(i64::MIN)==u64::MAX
        && u128::MAX.midpoint(u128::MAX)==u128::MAX
        && (-3i128).midpoint(2)==0 && (-3i64).midpoint(-2)==-2
        && i32::MIN.midpoint(i32::MAX)==0 && 1u8.abs_diff(255)==254
    }"#,
    );
}

#[test]
fn constants_use_the_receivers_width_and_the_results_signedness() {
    model(
        r#"
    const GAP:u128=i128::MIN.abs_diff(i128::MAX);
    const AVG:i128=(-3i128).midpoint(2);
    const HALF:u128=1u128.rotate_right(64);
    const FULL:i16=(-6i16).rotate_left(32);
    const EDGE:i8=i8::MIN.rotate_left(u32::MAX);
    const TOP:u128=u128::MAX.wrapping_mul(u128::MAX);
    const PREV:u8=0u8.wrapping_sub(2);
    const NEXT:i32=i32::MAX.wrapping_add(1);
    #[contract] pub fn constants()->bool ensures { result } {
        GAP==u128::MAX && AVG==0 && HALF==(1u128<<64)
        && FULL== -6 && EDGE==64 && TOP==1 && PREV==254 && NEXT==i32::MIN
    }"#,
    );
}

#[test]
fn constants_count_and_permute_the_exact_number_of_bits() {
    model(
        r#"
    const PRODUCT:u32=2u32.wrapping_mul(6);
    const POP:u32=2u32.count_ones();
    const POP16:u32=(-2i16).count_zeros();
    const HIGH:u32=(-4i8).leading_ones();
    const LOW:u32=0u16.trailing_zeros();
    const REVERSE:i8=1i8.reverse_bits();
    const SWAP:i16=128i16.swap_bytes();
    const POWER:u64=2u64.pow(47);
    const MOD:u128=3u128.wrapping_pow(5);
    const EUCLID:i32=(-7i32).rem_euclid(3);
    #[contract] pub fn constants()->bool ensures {result} {
        PRODUCT==12 && POP==1 && POP16==1 && HIGH==6 && LOW==16
        && REVERSE==i8::MIN && SWAP==i16::MIN
        && POWER==(1u64<<47) && MOD==243 && EUCLID==2
    }"#,
    );
}
