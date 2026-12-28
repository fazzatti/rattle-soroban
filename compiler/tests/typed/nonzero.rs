use crate::{diagnostic, model, proof_error};

#[path = "outcome_items.rs"]
mod outcome_items;
#[path = "ranges.rs"]
mod ranges;

#[test]
fn a_checked_divisor_keeps_zero_as_a_missing_value() {
    let body = r#"
        use core::num::{NonZero,NonZeroU32 as Divisor};
        fn divide(x:u32,by:Divisor)->u32{x/by}
        #[contract] pub fn quotient(x:u32,y:u32)->u32
            ensures{result==if y==0{0}else{x/y}}{
            let divisor:Option<NonZero<u32>>=NonZero::new(y);
            match divisor{Some(d)=>divide(x,d),None=>0}
        }"#;
    model(body);
    assert!(proof_error(&body.replace("divide(x,d)", "x%d")).contains("quotient"));
    model(
        r#"
        #[contract]pub fn divide(x:u32,y:u32)->u32
            traps_if{y==0} ensures{result==x / y}{
            x/core::num::NonZeroU32::new(y).unwrap()
        }"#,
    );
}

#[test]
fn positive_words_keep_their_width_and_never_wrap_to_zero() {
    model(
        r#"
        use core::num::{NonZero,NonZeroU8,NonZeroU32};
        type Scale=NonZero<u8>;
        const STEP: Scale = NonZeroU8::new(3).unwrap();
        const FIRST: NonZeroU32=NonZeroU32::MIN;
        #[contract] pub fn edges()->bool ensures{result}{
            let a=NonZero::<u8>::MAX;
            let b=Scale::MIN;
            NonZeroU8::BITS==8 && FIRST.get()==1 && NonZeroU8::new(0).is_none() &&
                a.get()==255 && u8::from(b)==1 && STEP.checked_mul(b).unwrap().get()==3 &&
                a.checked_mul(STEP).is_none() && a.saturating_mul(STEP)==a &&
                a.checked_add(1).is_none() && b.checked_add(1).unwrap().get()==2 &&
                a.saturating_add(1)==a && a.midpoint(b).get()==128 &&
                a.div_ceil(STEP).get()==85 && b.div_ceil(a)==b &&
                a.checked_next_power_of_two().is_none() && STEP.checked_next_power_of_two().unwrap().get()==4 &&
                a.count_ones().get()==8 && STEP.trailing_zeros()==0 && STEP.leading_zeros()==6 &&
                a.ilog2()==7 && a.ilog10()==2 && a.isqrt().get()==15 &&
                !STEP.is_power_of_two() && STEP.checked_pow(3).unwrap().get()==27 &&
                STEP.saturating_pow(11)==a
        }"#,
    );
}

#[test]
fn signed_extremes_have_an_overflow_flag_or_a_checked_error() {
    model(
        r#"
        use core::num::NonZeroI8 as N;
        #[contract] pub fn edges()->bool ensures{result}{
            let min=N::MIN;
            let max=N::MAX;
            let minus=N::new(-1).unwrap();
            let (a,ax)=min.overflowing_abs();
            let (b,bx)=min.overflowing_neg();
            min.get()==-128 && min.is_negative() && max.is_positive() &&
               min.checked_abs().is_none() && min.checked_neg().is_none() &&
               minus.checked_abs().unwrap().get()==1 && minus.checked_neg().unwrap().get()==1 &&
               min.wrapping_abs()==min && min.wrapping_neg()==min &&
               min.saturating_abs()==max && min.saturating_neg()==max &&
               min.saturating_mul(minus)==max && min.saturating_mul(max)==min &&
               a==min && b==min && ax && bx &&
               min.unsigned_abs().get()==128 && minus.cast_unsigned().cast_signed()==minus &&
               minus.abs().get()==1 && (-max).get()==-127 &&
               min.leading_zeros()==0 && min.trailing_zeros()==7
        }"#,
    );
}
#[test]
fn divisor_guest_proofs_fail_if_a_quantity_check_is_removed() {
    let guest = include_str!("../parity/divisors/contract.rt");
    let (_, source) = guest.split_once("#![soroban]").unwrap();
    model(source);
    let wrong = source.replace("Some(lot.get())", "Some(0)");
    assert!(proof_error(&wrong).contains("lot"));
}

#[test]
fn invalid_nonzero_inputs_and_abi_leaks_are_diagnosed() {
    for (body, why) in [
        ("NonZeroU32::from_mut(&mut x)", "mutable NonZero views"),
        ("NonZeroU32::new_unchecked(0)", "unsafe NonZero operations"),
        ("NonZeroU32::ZERO", "unknown NonZero constant"),
        ("NonZero::MAX", "specify the integer type"),
        ("NonZero::new(true)", "primitive integer"),
        ("NonZero::<bool>::new(true)", "primitive integer"),
        ("NonZero::new(z)", "requires a primitive"),
        ("NonZeroU32::new(1u8)", "requires a primitive"),
        ("NonZero::get(x)", "expected a NonZero receiver"),
        ("NonZeroU32::get()", "expected a NonZero receiver"),
        ("NonZeroU32::from(x)", "try_from"),
        ("NonZeroU8::from(z)", "narrowing"),
        ("NonZeroU32::from_str(x)", "string literal"),
        ("z.unknown()", "unsupported NonZero method"),
        ("z.into()", "annotate the target"),
        ("z + z", "invalid NonZero operation"),
        ("x / NonZeroU8::MIN", "matching primitive widths"),
        ("-z", "unsupported NonZero method"),
        ("z.checked_add(-1i32)", "expected U32"),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn bad(){{let mut x=2u32;let z=NonZeroU32::new(x).unwrap();let _={body};}}"
        ));
        assert!(err.contains(why), "{body}: {err}");
    }
    for body in [
        "#[contract]pub fn f(x:NonZeroU32)->u32{x.get()}",
        "#[contract]pub fn f()->Option<NonZero<u64>>{NonZeroU64::new(3)}",
        "#[contracttype]struct Row{n:NonZeroU32}#[contract]pub fn f(){}",
        "#[contract]pub fn f(){let _=NonZeroU32::MIN as Val;}",
    ] {
        let err = diagnostic(body);
        assert!(err.contains("NonZero is local"), "{body}: {err}");
    }
}
#[test]
fn checked_private_results_and_parenthesized_divisors() {
    model(
        r#"
        use core::num::{NonZero, NonZeroU32, TryFromIntError, ParseIntError};
        type Checked = Result<NonZeroU32, TryFromIntError>;
        fn checked(n:u32)->Checked { NonZeroU32::try_from(n) }
        fn parse()->Result<NonZeroU32, ParseIntError> { "2".parse() }
        #[contract]pub fn scaled(x:u32)->u32 ensures {result==x/2}{
            let d: NonZeroU32=NonZero::new(2).unwrap();
            let k: NonZeroU32=NonZero::new(2).expect("two");
            let ignored=x / { let s=checked(2).unwrap();s };
            if x % (k) == 0 {x / (parse().unwrap())} else {x / (d)}
        }"#,
    );
    assert!(diagnostic(
        "#[contract]pub fn f()->Result<NonZeroU32,TryFromIntError>{NonZeroU32::try_from(1)}"
    )
    .contains("local Result"));
}
#[test]
fn aliases_and_generic_names_resolve_in_both_import_styles() {
    model(
        r#"
        use std::num::{NonZero as Word,NonZeroUsize,NonZeroIsize};
        type Positive<T> = Word<T>;
        fn next(n:Positive<u16>)->Positive<u16>{ n.saturating_add(1) }
        #[contract]pub fn words()->bool ensures{result}{
            let one:Word<usize>=NonZeroUsize::MIN;
            let neg:Word<isize>=NonZeroIsize::MIN;
            let a=Positive::<u16>::new(255).unwrap();
            let b=next(a);
            let count=NonZero::get(b);
            let d:NonZeroU32=NonZero::MIN;
            let w:NonZeroI64=NonZeroI64::from(d);
            let copied:NonZeroU128=one.into();
            let bits:u128=copied.into();
            let large=[NonZeroU128::MAX,copied];
            NonZeroUsize::BITS==32 && one.get()==1 && neg.get()==i32::MIN &&
                NonZeroI16::BITS==16 && NonZeroI128::BITS==128 &&
                NonZeroU64::BITS==64 && w.get()==1 && count==256 && bits==1 &&
                large[0].get()==u128::MAX && large[1].get()==bits
        }"#,
    );
}

#[test]
fn checked_conversions_keep_failed_words_out_of_the_success_arm() {
    model(
        r#"
        use core::num::{NonZeroU32, NonZeroU8, NonZeroI64, TryFromIntError};
        #[contract] pub fn fit(x:u32)->u32
            ensures {result==if x>0&&x<=255{x}else{0}}{
            let direct:Result<NonZeroU32,TryFromIntError>=x.try_into();
            if let Ok(n)=direct {
                match NonZeroU8::try_from(n) {
                    Ok(small)=>small.get() as u32,
                    Err(_)=>0
                }
            }else{0}
        }"#,
    );
    model(
        r#"
        #[contract]pub fn signed()->bool ensures{result}{
            let n=NonZeroI128::new(-7).unwrap();
            let big=NonZeroU128::MAX;
            let tiny=NonZeroU32::try_from(8u32).unwrap();
            NonZeroU32::try_from(0u32).is_err() &&
                NonZeroU128::try_from(n).is_err() && NonZeroI128::try_from(big).is_err() &&
                NonZeroI8::try_from(n).unwrap().get()== -7 &&
                NonZeroI16::try_from(tiny).unwrap().get()==8
        }"#,
    );
}

#[test]
fn decimal_literals_reject_invalid_syntax_zero_and_out_of_range() {
    model(
        r#"
        use core::num::{NonZeroU8, NonZeroI8, ParseIntError};
        use core::str::FromStr;
        #[contract]pub fn parse()->bool ensures{result}{
            let good:Result<NonZeroU8,ParseIntError>="+255".parse();
            let min=NonZeroI8::from_str("-128").unwrap();
            good.unwrap().get()==255 && min==NonZeroI8::MIN &&
                "127".parse::<NonZeroI8>().unwrap()==NonZeroI8::MAX &&
                "0".parse::<NonZeroU8>().is_err() && "-0".parse::<NonZeroI8>().is_err() &&
                "-1".parse::<NonZeroU8>().is_err() && "256".parse::<NonZeroU8>().is_err() &&
                "1_0".parse::<NonZeroU8>().is_err() && "7 ".parse::<NonZeroU8>().is_err()
        }"#,
    );
}

#[test]
fn bit_or_and_division_assignments_keep_nonzero_operands_and_order() {
    model(
        r#"
        #[contract]pub fn updates()->bool ensures{result}{
            let mut d=NonZeroU32::new(2).unwrap();
            let mut calls=0u32;
            d |= 1;
            d |= NonZeroU32::new({calls+=1;4}).unwrap();
            let mut n=25u32;
            let mut r=n;
            n /= d;
            r %= d;
            let x=8|d;
            let y=d|8;
            let z=d|NonZeroU32::MIN;
            let p=33/d;
            calls==1 && d.get()==7 && n==3 && r==4 && x.get()==15 && y==x && z==d && p==4
        }"#,
    );
}

#[test]
fn ordering_uses_numeric_values_including_negative_and_large_words() {
    model(
        r#"
        use core::num::NonZeroI128 as Word;
        #[contract]pub fn order()->bool ensures{result}{
            let x=Word::new(-1).unwrap();
            let y=Word::new(3).unwrap();
            let min=Word::MIN;
            let max=Word::MAX;
            Word::get(x)== -1 && NonZero::<i128>::get(y)==3 && x!=y && y>x &&
                y>=x && y>=y && x<=y && min<x && x<y && y<max &&
                x.cmp(&max).is_lt() && y.partial_cmp(&min).unwrap().is_gt() &&
                x.min(y)==x && x.max(y)==y && min.clamp(x,y)==x && max.clamp(x,y)==y
        }"#,
    );
}

#[test]
fn invalid_nonzero_assignments_and_conversions_do_not_create_values() {
    for (body, why) in [
        ("let _:u64=z.into();", "converts to its primitive"),
        ("z=0;", "expected NonZero"),
        ("x|=z;", "expected U32"),
        ("let _=z as u32;", "invalid conversion"),
        ("let _=z.try_into();", "try_into"),
        ("let _=z.try_into::<NonZeroU64>();", "annotate the Result"),
        ("let _:Result<u64,_>=z.try_into();", "try_into"),
        ("let _=\"1\".parse::<NonZeroU32,u32>();", "parse"),
        ("let _=\"1\".parse::<U256>();", "Rust primitive integer"),
        (
            "let _=NonZeroI32::MIN.checked_add(1);",
            "unsupported NonZero method",
        ),
        ("let _=NonZeroU32::new(z);", "matching width"),
        (
            "let _=NonZeroI32::MIN.div_ceil(NonZeroI32::MAX);",
            "unsupported NonZero method",
        ),
        ("let _=1i32/NonZeroI32::MIN;", "invalid NonZero operation"),
        ("let _=z.unchecked_mul(z);", "unsupported NonZero method"),
    ] {
        let error = diagnostic(&format!(
            "#[contract]pub fn invalid(){{let mut x=2u32;let mut z=NonZeroU32::MIN;{body}}}"
        ));
        assert!(error.contains(why), "{body}: {error}");
    }
}

#[test]
fn function_items_can_filter_zero_then_extract_the_checked_word() {
    model(
        r#"
    use core::num::{NonZero,NonZeroU32,NonZeroU64};
    #[contract]pub fn relay(x:u32)->Option<u64>
       ensures{result.is_none()==(x==0)}
       ensures{result.is_none()||result.unwrap()==x as u64}{
       Some(x).and_then(NonZeroU32::new).map(NonZeroU64::from).map(NonZero::get)
    }"#,
    );
    model(
        r#"
    #[contract]pub fn abs()->u32 ensures{result==15}{
       let x=NonZeroI32::new(-15);
       x.map(NonZeroI32::unsigned_abs).map(NonZeroU32::get).unwrap()
    }"#,
    );
    for (value, why) in [
        ("Some(1u32).map(NonZeroU32::get)", "callback receiver"),
        (
            "NonZeroU32::new(3).map(NonZeroU8::get)",
            "wrong integer type",
        ),
        ("Some(1u32).and_then(NonZeroU8::new)", "matching width"),
    ] {
        let err = diagnostic(&format!("#[contract]pub fn fail(){{let _={value};}}"));
        assert!(err.contains(why), "{value}: {err}");
    }
}
