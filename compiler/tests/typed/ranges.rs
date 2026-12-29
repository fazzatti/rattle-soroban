use crate::{diagnostic, model, proof_error};

#[test]
fn signed_open_closed_and_unbounded_ranges_use_the_needle_width() {
    let body = r#"
    use core::ops::RangeBounds;
    #[contract]pub fn in_band(x:i32)->bool
      ensures{result==(x>= -3 && x<7)}{
        (-3..7).contains(&x)
    }
    #[contract]pub fn closed(x:i32)->bool
      ensures{result==(x>= -3 && x<=7)}{
        (-3..=7).contains(&x)
    }
    #[contract]pub fn edges(x:u32)->bool ensures{result}{
        (..).contains(&x) && (..=u32::MAX).contains(&x) &&
        (0..).contains(&x) && !(0..0).contains(&x) &&
        ((..77).contains(&x)==(x<77)) && (!(9..=0).contains(&x))
    }"#;
    model(body);
    assert!(proof_error(&body.replace("x<7", "x<=7")).contains("in_band"));
}

#[test]
fn endpoints_and_needle_each_evaluate_once_in_source_order() {
    model(
        r#"
    #[contract]pub fn once()->bool ensures{result}{
        let mut n=0u32;
        let included=({n=n*10+1; 1u32}..={n=n*10+2; 9u32}).contains(&{n=n*10+3; 9u32});
        let empty=({n=n*10+4; 9}..{n=n*10+5; 1}).contains(&{n=n*10+6; 0});
        included && !empty && n==123456
    }"#,
    );
}

#[test]
fn letters_and_local_words_use_their_rust_order() {
    model(
        r#"
    use core::num::{NonZeroI16,Wrapping};
    #[contract]pub fn included()->bool ensures{result}{
        let lower=NonZeroI16::new(-2).unwrap();
        let upper=NonZeroI16::new(3).unwrap();
        let needle=NonZeroI16::new(-1).unwrap();
        let words=[9i32,10,20];
        let below=words.iter().any(|n|(0..10).contains(n));
        let middle="ab";
        below && ('a'..='z').contains(&'s') && ("a".."zzz").contains(&middle) &&
        (-2..=2).contains(&0) && (lower..upper).contains(&needle) &&
        (Wrapping(-2)..Wrapping(1)).contains(&Wrapping(0)) &&
        (NonZero::new(-1).unwrap()..).contains(&NonZero::new(1).unwrap()) &&
        (Wrapping(-2i8)..Wrapping(1i8)).contains(&Wrapping(0i8))
    }"#,
    );
}

#[test]
fn membership_checks_the_item_reference_and_both_endpoint_types() {
    for (expr, why) in [
        ("(0..1).contains(0)", "shared reference"),
        ("(0..1).contains()", "range contains"),
        ("(0u32..=1u64).contains(&0)", "expected U32"),
        ("(0u32..1u32).contains(&0u64)", "expected U32"),
        ("(0u32..1u32).contains(&0u8)", "expected U32"),
        ("(0u32..1u32).contains(&'a')", "expected U32"),
    ] {
        let err = diagnostic(&format!("#[contract]pub fn check()->bool{{{expr}}}"));
        assert!(err.contains(why), "{expr}: {err}");
    }
}

#[test]
fn saved_range_endpoints_advance_before_individual_breaks() {
    model(
        r#"use core::ops::RangeInclusive;
    #[contract]pub fn ord()->bool ensures{result}{
        let mut a=2u32..6;
        let start=a.start;
        let lo=a.next().unwrap();
        let hi=a.next_back().unwrap();
        let rest=a.len();
        let mut other=RangeInclusive::new(0u8,1u8);
        let b=other.next_back();
        let c=other.next();
        let hint=other.size_hint();
        let mut top=u32::MAX..=u32::MAX;
        let final_item=top.next();
        let mut sliced=4u32..;
        let huge=sliced.size_hint();
        let four=sliced.next();
        let edge=7u32..;
        let under=..11u32;
        let through=..=8u32;
        lo==start && hi==5 && a.start==3 && a.end==5 && rest==2 && !a.is_empty() &&
        !a.contains(&2u32) && a.contains(&4u32) && !(5u32..5).contains(&5) &&
        b==Some(1u8) && c==Some(0u8) && other.is_empty() && !other.contains(&0u8) &&
        hint.0==0 && hint.1==Some(0usize) && other.len()==0 &&
        final_item==Some(u32::MAX)&&top.is_empty()&&top.next().is_none() &&
        four==Some(4u32)&&sliced.start==5&&huge.0==usize::MAX&&huge.1.is_none() &&
        edge.contains(&8u32)&&under.contains(&10u32)&&through.contains(&8u32)
    }"#,
    );
}

#[test]
fn temporary_ranges_and_infinite_prefixes_can_be_queried_without_overflow() {
    model(
        r#"#[contract]pub fn check()->bool ensures{result}{
        let a=core::ops::RangeInclusive::new(1u32,3);
        let lo=*a.start();
        let last=*a.end();
        let pair=a.into_inner();
        let b=(9u32..=8).is_empty();
        let c=core::ops::RangeInclusive::new(0u32,1).next();
        let d=(8u32..).take(2).sum::<u32>();
        lo==pair.0 && last==pair.1 && b && c==Some(0u32)&&d==17
    }"#,
    );
    model(
        r#"#[contract]pub fn next(n:u32)->u32 traps_if{n==u32::MAX} ensures{result==n}{
       let mut open=n..;
       open.next().unwrap()
    }"#,
    );
}

#[test]
fn errors_keep_range_shapes_separate() {
    for (code, text) in [
        ("let r=(1..);let _=r.is_empty();", "finite range"),
        ("let r=..=7;let _=r.next();", "requires a start"),
        ("let r=..=7;let _=r.start;", "omits"),
        ("let r=1..7;let _=r.into_inner();", "RangeInclusive"),
        ("let r=1..7;let _=r.contains(4);", "shared reference"),
        ("let r=1..7;let _=r.foo;", "range field"),
        ("let r=1..=7;let _=r.start;", "closed range"),
        ("let mut r=1u32..;let _=r.next_back();", "open-ended"),
        ("let r=1u32..4;let _=r.is_empty::<u32>();", "infer"),
        (
            "let r=core::ops::RangeInclusive::new(1u32);",
            "RangeInclusive::new",
        ),
    ] {
        let msg = diagnostic(&format!("#[contract]pub fn nope(){{{code}}}"));
        assert!(msg.contains(text), "{code} {msg}");
    }
}

#[test]
fn saved_ranges_copy_only_when_the_rust_type_does() {
    model(
        r#"
    use core::ops::{Range,RangeFrom,RangeInclusive,RangeTo,RangeFull,RangeToInclusive};
    #[contract] pub fn saved()->bool ensures{result}{
        let mut all:RangeInclusive<u8>=RangeInclusive::<u8>::new(1,3);
        let left=all.next();
        let mut clone:RangeInclusive<u8>=all.clone();
        let x=clone.next_back();
        let original=*all.end();
        let mut moved=clone;
        let y=moved.next();
        let exhausted=moved.clone().next().is_none();
        let mut small:Range<i16>=-2..3;
        let a=small.next();
        let b=small.clone().rev().next();
        let mut open:RangeFrom<u16>=23..;
        let c=open.next();
        let one:RangeTo<u8>=..4;
        let copy=one;
        let two:RangeToInclusive<_>=..=14u8;
        let all:RangeFull=..;
        left==Some(1u8) && x==Some(3u8)&&original==3u8&&y==Some(2u8)&&exhausted&&
        a==Some(-2i16) && b==Some(2i16) && small.start== -1i16 && small.end==3i16 &&
        c==Some(23u16) && one.end==copy.end && two.end==14u8 && all.contains(&11u8) &&
        (3u32..4).start==3u32 && (..=9u8).end==9u8
    }"#,
    );
}

#[test]
fn a_failed_next_if_may_still_hold_a_typed_zero() {
    model(
        r#"#[contract] pub fn f(n:u32)->bool ensures{result}{
        let mut q=(0u32..n).peekable();
        let popped=q.next_if_eq(&0u32);
        let mut seats=n..=n;
        let next=seats.next_back();
        popped.is_some()==(n!=0) && next.is_some() && seats.is_empty()
    }"#,
    );
}

#[test]
fn moving_a_range_preserves_cursor_order_for_by_ref_and_for_loops() {
    model(
        r#"#[contract] pub fn work()->bool ensures{result}{
        let mut from=1u32..5;
        let one=from.by_ref().take(1).sum::<u32>();
        let mut code=one;
        let mut back=from.rev();
        let next=back.next().unwrap();
        for i in back{code=code*10+i;}
        code==132 && next==4
    }"#,
    );
}

#[test]
fn range_moves_and_type_errors_are_visible_at_the_binding() {
    for (body, why) in [
        ("let (a,b)=1u32..2;", "range to a name"),
        ("let ref a=1u32..2;", "fresh name"),
        ("let a:(u32,u32)=1u32..2;", "range type"),
        ("let a:RangeInclusive<u8>=1u32..2;", "expected U8"),
        ("let a:RangeInclusive<u8>=1u8..2;", "range declaration"),
        ("let a:Range<u8,u8>=1u8..2;", "one range endpoint"),
        ("let a=3u32..6;let b=a;let x=a.start;", "already been moved"),
        (
            "let a=3u32..=6;let b=a.into_inner();let x=a.end();",
            "already been moved",
        ),
        ("let a=3u32..6;let x=a.next();", "mutable binding"),
        ("let a=3u32..6;let x=a.clone(1);", "range clone"),
        (
            "let a=3u32..6;let x=a.sum::<u32>();let z=a.len();",
            "already been moved",
        ),
        (
            "let a=3u32..6;let x=a.clone();let y:Range<u8>=x;",
            "range declaration",
        ),
        (
            "let a=3u32..6;let _=a.by_ref().take(1).count();",
            "mutable binding",
        ),
        (
            "let mut x=[3u32].iter().peekable();let a=x.next_if_map_mut(|v|Some(1u32));",
            "copy the iterator items",
        ),
    ] {
        let msg = diagnostic(&format!(
            "use core::ops::{{Range,RangeInclusive}}; #[contract]pub fn bad(){{{body}}}"
        ));
        assert!(msg.contains(why), "{body} {msg}")
    }
}
