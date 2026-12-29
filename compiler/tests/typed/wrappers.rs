use crate::{diagnostic, model, proof_error};

#[test]
fn counter_policies_have_different_obligations_on_overflow() {
    let guest = include_str!("../parity/counters/contract.rt");
    let (_, source) = guest.split_once("#![soroban]").unwrap();
    model(source);
    let wrong = source.replace("ring += Wrapping(step);", "ring -= Wrapping(step);");
    assert!(proof_error(&wrong).contains("advance"));
}
#[test]
fn local_words_and_invalid_operations_fail_closed() {
    for (body, reason) in [
        ("Wrapping(true)", "primitive integer"),
        ("Saturating::<u32>(3u8)", "matching Rust primitive"),
        ("Wrapping::<U256>(1)", "primitive integer"),
        ("Saturating::<I256>(1)", "primitive integer"),
        ("Saturating::<bool>(true)", "primitive integer"),
        ("Wrapping::<u32>::MAX", "unknown stable"),
        ("Saturating::MAX", "supply the primitive type"),
        ("Wrapping(1u32).count_ones()", "unsupported stable"),
        ("Saturating(1u32).abs()", "unsupported stable"),
        ("Saturating(1i32).is_power_of_two()", "unsupported stable"),
        ("Saturating(2u32)<<1", "does not implement shifts"),
        ("-Saturating(2u32)", "negation needs a signed"),
        (
            "Saturating::to_le()",
            "expected an arithmetic wrapper argument",
        ),
        (
            "Saturating::from_be(Wrapping(3u32))",
            "matching Saturating receiver",
        ),
        (
            "Some(Wrapping(3u32)).map(Saturating::swap_bytes)",
            "matching Saturating receiver",
        ),
        ("Wrapping(2u32) + 3", "expected Wrapping"),
        ("Wrapping(2u32) + Saturating(3u32)", "expected Wrapping"),
        (
            "Saturating(2u32) + Saturating(3u64)",
            "matching Rust primitive",
        ),
        ("Wrapping(2u32).1", "unknown field"),
        ("Saturating(2u32) as u32", "invalid conversion"),
        ("Wrapping(2u32) as Val", "Wrapping and Saturating are local"),
    ] {
        let error = diagnostic(&format!("#[contract]pub fn bad(){{let _={body};}}"));
        assert!(error.contains(reason), "{body}: {error}");
    }
    for code in [
        "#[contract]pub fn bad(n:Wrapping<u32>)->u32{n.0}",
        "#[contract]pub fn bad()->Option<Saturating<i64>>{None}",
        "#[contracttype]struct Wire{raw:Wrapping<u64>}#[contract]pub fn bad(){}",
    ] {
        let err = diagnostic(code);
        assert!(err.contains("Wrapping and Saturating are local"), "{err}");
    }
    let err = diagnostic("#[contract]pub fn bad(){let Wrapping(n)=Saturating(1u32);}");
    assert!(err.contains("expected a Saturating tuple pattern"), "{err}");
}

#[test]
fn endpoints_aliases_and_defaults_have_primitive_width() {
    model(
        r#"
        use core::num::{Wrapping as Ring,Saturating as Cap};
        type Meter = Cap<i8>;
        type Counter<T> = Cap<T>;
        const RESET: Ring<u32> = Ring(0);
        const LIMIT: Meter = Meter::MAX;
        #[contract]pub fn bounds()->bool ensures{result}{
            let high:Cap<u128>=Cap::MAX;
            let low=Counter::<i128>::MIN;
            let a:Ring<usize>=Default::default();
            let b=Cap::<isize>::default();
            let c:Meter=Cap::default();
            let d=Ring::<u128>(u128::MAX);
            high.0==u128::MAX && low.0==i128::MIN && LIMIT.0==127 &&
                Meter::MIN.0== -128 && Meter::BITS==8 &&
                Cap::<usize>::BITS==32 && Cap::<isize>::BITS==32 &&
                a==RESET && b.0==0 && c.0==0 && (d+Ring(1)).0==0
        }"#,
    );
}

#[test]
fn distinct_overflow_policies_and_tuple_field_updates() {
    model(
        r#"
        use std::num::{Wrapping as W,Saturating as S};
        fn step(x:W<u8>)->W<u8>{ W(1)+x }
        #[contract]pub fn updates()->bool ensures{result}{
            let mut n=W(255u8);
            let before=n;
            n += 2;
            n.0 += 3;
            n *= 66;
            n /= W(2);
            n %= 3;
            n <<= 9usize;
            n >>= 1;
            let mut k=S(4u16);
            let mut calls=0u32;
            k += S({calls+=1;u16::MAX});
            k -= 5;
            k &= 255;
            k ^= S(128);
            k |= 1;
            let W(value) = n;
            let std::num::Saturating(byte) = k;
            let mut copy=before;
            copy.0=10;
            before.0==255 && copy.0==10 && step(before).0==0 &&
                value==1 && byte==123 && calls==1 &&
                (-W(1u8)).0==255 && (!S(0u8)).0==255 &&
                (-W(i32::MIN)).0==i32::MIN && (-S(i32::MIN)).0==i32::MAX
        }"#,
    );
}

#[test]
fn order_and_destructuring_retain_signed_bits() {
    model(
        r#"
        use core::num::{Saturating, Wrapping};
        #[contract]pub fn checks()->bool ensures{result}{
            let a=Saturating(i32::MIN);
            let b=Saturating(i32::MAX);
            let c=Saturating(23);
            let is_min = match a {Saturating(i32::MIN)=>true,_=>false};
            let w=Wrapping(u128::MAX);
            let x=Wrapping(2u128);
            let y=match w {Wrapping(value)=>value};
            a<b && a.min(b)==a && b.max(a)==b && a.lt(&b) &&
                c.clamp(a,b)==c && a.clamp(c,b)==c && a.cmp(&b).is_lt() &&
                b.partial_cmp(&a).unwrap().is_gt() && is_min &&
                w>x && w.cmp(&x).is_gt() && y==u128::MAX
        }"#,
    );
}

#[test]
fn iterators_and_method_items_apply_the_selected_policy() {
    model(
        r#"
        use core::num::{Wrapping,Saturating};
        #[contract]pub fn aggregate()->bool ensures{result}{
            let items=[250u8,2,8];
            let x=items.into_iter().map(Wrapping).sum::<Wrapping<u8>>();
            let y=items.into_iter().map(Saturating).sum::<Saturating<u8>>();
            let a=items.into_iter().map(Wrapping).product::<Wrapping<u8>>();
            let b=items.into_iter().map(Saturating).product::<Saturating<u8>>();
            let negative=Some(-128i8).map(Saturating::<i8>).map(Saturating::abs);
            let reversed:Option<Wrapping<u8>>=Some(Wrapping(1u8)).map(Wrapping::<u8>::reverse_bits);
            let swap=Some(Saturating(1u16)).map(Saturating::from_be);
            x.0==4 && y.0==255 && a.0==160 && b.0==255 &&
                negative.unwrap().0==127 && reversed.unwrap().0==128 && swap.unwrap().0==256
        }"#,
    );
}
#[test]
fn late_use_constrains_literals_without_implicit_casts() {
    model(
        r#"
        use core::num::{NonZero,Wrapping,Saturating};
        #[contract]pub fn infer()->bool ensures{result}{
            let mut n=Wrapping(1);
            n+=2u8;
            let value=Wrapping(29);
            let wide:u64=value.0;
            let direct:i128=Wrapping(1).0;
            let flipped:i8=(-Wrapping(2)).0;
            let total:i64=(Saturating(2)+Saturating(2)).0;
            let hi:Wrapping<u16>=Wrapping(1).max(Wrapping(2));
            let one=NonZero::new(1).unwrap();
            let neg:i32=one.get();
            let two=NonZero::new(2).unwrap();
            let x=10u64/two;
            let y=8u64/if true {2} else {3};
            let z=20u128/NonZero::new(5).unwrap();
            let q:u8=NonZero::new(2).unwrap().get();
            let mut k=Wrapping(2u8);
            let increment=Wrapping(3);
            k+=increment;
            k+=&(1u8);
            k+=2+1;
            n.0==3 && wide==29 && direct==1 && flipped== -2 && total==4 &&
                hi.0==2 && neg==1 && x==5 && y==4 && z==4 && q==2 && k.0==9
        }"#,
    );
    for bad in ["w+=1u8;", "w+=Saturating(2u32);"] {
        let err = diagnostic(&format!(
            "#[contract]pub fn invalid(){{let mut w=Wrapping(1u32);{bad}}}"
        ));
        assert!(err.contains("expected"), "{bad}: {err}");
    }
}

#[test]
fn compound_places_evaluate_in_rust_order_and_borrow_once() {
    model(
        r#"
        use core::num::{NonZeroU32, Wrapping, Saturating};
        #[contract]pub fn bins()->bool ensures{result}{
            let mut order=0u32;
            let mut bins=[Wrapping(u8::MAX),Wrapping(3u8)];
            bins[{order=order*10+1;0}] += {order=order*10+2;3u8};
            let mut left=Saturating(250u8);
            let p=&mut left;
            *p+=9;
            let mut words=[NonZeroU32::MIN;2];
            words[1]|=4;
            let mut totals=[17u32,13];
            totals[{order=order*10+3;1}] /= {order=order*10+4;words[1]};
            let mut ints=[1u32];
            ints[{order=order*10+5;0}] += {order=order*10+6;7};
            order==123465 && bins[0].0==2 && bins[1].0==3 && left.0==255 &&
                words[1].get()==5 && totals[1]==2 && ints[0]==8
        }"#,
    );
}

#[test]
fn loose_constructor_spelling_does_not_capture_a_user_tuple_struct() {
    model(
        r#"
        struct Wrapping(u32);
        #[contract]pub fn plain()->u32 ensures{result==1}{ Wrapping(1).0 }
        "#,
    );
}

#[test]
fn references_and_checked_signed_remainder_keep_their_traps() {
    model(
        r#"
        use core::num::{Wrapping, Saturating};
        #[contract]pub fn div(x:i64, d:i64)->(i64,i64)
            traps_if{d==0}
            ensures{result.0==x.wrapping_div(d)}
            ensures{result.1==x.wrapping_rem(d)}{
            let a=Wrapping(x);
            let b=Wrapping(d);
            ((&a/&b).0,(&a%&b).0)
        }
        #[contract]pub fn rem(x:i64,d:i64)->i64
            traps_if{d==0||(x==i64::MIN && d== -1)}
            ensures{result==x%d}{
            let mut a=Saturating(x);
            a%=d;
            a.0
        }"#,
    );
}
