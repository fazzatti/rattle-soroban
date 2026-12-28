use crate::{error, model, rejected};

#[test]
fn slice_constrains_unsuffixed_locals_through_saved_and_cloned_endpoints() {
    for range in [
        "..end",
        "..3",
        "first..end",
        "first..=end",
        "core::ops::RangeInclusive::new(first,end)",
    ] {
        model(&format!(
            r#"
            #[contractimpl] impl Test {{
                pub fn inferred(data:Bytes)->u32 reads {{}} requires {{data.len()>=4}}
                    ensures {{result=={}}}
                {{
                    let first=1;
                    let end=3;
                    let page={range};
                    data.slice(page.clone()).len()
                }}
            }}"#,
            if range == "first..end" { 2 } else { 3 }
        ));
    }
}

#[test]
fn rest_keeps_current_end_and_empty_exhausted_spans() {
    model(
        r#"
        #[contractimpl] impl Test {
            pub fn rest(data:Vec<u32>,start:u32,end:u32)->Vec<u32>
                reads {} requires { start<=end && end<data.len() }
                ensures {result.len()==end-start}
            {
                let mut page=start..=end;
                let _=page.next();
                data.slice(page)
            }
        }"#,
    );
}

#[test]
fn renamed_and_borrowed_bounds_keep_the_sdk_word_width() {
    model(
        r#"
        use std::ops::Bound as Cut;
        #[contractimpl] impl Test {
            pub fn window(data:Bytes,start:u32,end:u32)->Bytes
                reads {} requires { start<=end && end<data.len() }
                ensures {result.len()==end-start}
            {
                let limits=(Cut::<&u32>::Excluded(&start),Cut::Included(&end));
                data.slice(limits)
            }
        }"#,
    );
    invalid(
        "data.slice((Bound::<u64>::Included(0),Bound::<u64>::Excluded(3)))",
        "Bound<U32>",
    );
}

fn invalid(body: &str, reason: &str) {
    let source = format!(
        r#"
        use core::ops::{{Bound,Range,RangeInclusive}};
        use core::ops::Bound::{{Included,Excluded,Unbounded}};
        #[contractimpl] impl Test {{
            pub fn bad(data:Bytes)->Bytes {{ {body} }}
        }}"#
    );
    let why = error(&source);
    assert!(why.contains(reason), "{body}: {why} (expected {reason})");
}

#[test]
fn reject_non_bounds_and_wrong_bound_generic_arguments() {
    for (range, why) in [
        ("1u32", "slice expects a range"),
        ("(1u32,2u32)", "Included"),
        ("(Included(0),)", "range bound pair"),
        ("(Included(0),Unbounded(0))", "Included(value)"),
        ("(Unbounded,Unbounded)", "specify the endpoint type"),
        ("(Included,Excluded(2))", "Included(value)"),
        ("(Included(),Excluded(2))", "range bound"),
        ("(Bad::Included(0),Unbounded)", "Included"),
        (
            "(core::ops::Bound::<u64>::Included(0),Unbounded)",
            "Bound<U32>",
        ),
        ("(Bound::Included::<u32,u32>(0),Unbounded)", "one Bound"),
        ("(Bound::<usize>::Unbounded,Excluded(1))", "Bound<U32>"),
        ("(Bound::<u32>::Included::<u32>(0),Unbounded)", "type once"),
        ("(Included(&0u32),Excluded(1u32))", "two owned"),
        ("(Included(&&0u32),Unbounded)", "two owned"),
        ("(Included(0u64),Excluded(1u64))", "must be u32"),
        ("(Included(0usize),Unbounded)", "must be u32"),
        ("0..2usize", "must be u32"),
        ("RangeInclusive::<u64>::new(0,2)", "must be u32"),
    ] {
        invalid(&format!("data.slice({range})"), why);
    }
}

#[test]
fn saved_bounds_have_explicit_type_ownership_and_move_checks() {
    for (body, why) in [
        (
            "let (a,b)=(Included(0),Excluded(2)); data",
            "bind the slice bounds to a name",
        ),
        ("let ref a=(Included(0),Excluded(2)); data", "fresh name"),
        ("let a:u32=(Included(0),Excluded(2)); data", "tuple type"),
        (
            "let a:(u32,u32)=(Included(0),Excluded(2)); data",
            "core::ops::Bound",
        ),
        (
            "let a:((),())=(Included(0),Excluded(2)); data",
            "expected Bound",
        ),
        (
            "let a:(Bound,Bound)=(Included(0),Excluded(2)); data",
            "one Bound",
        ),
        (
            "let a:(Bound<u32>,Bound<u32>,Bound<u32>)=(Included(0),Excluded(2)); data",
            "range bound pair",
        ),
        (
            "let a:(Bound<u64>,Bound<u64>)=(Included(0),Excluded(2)); data",
            "Bound<U32>",
        ),
        (
            "let a=(Included(0),Excluded(2));let b=&a;data",
            "pair of slice bounds by value",
        ),
        (
            "let a=(Included(0),Excluded(2));data.slice(&a)",
            "slice expects a range",
        ),
        ("let page:Range<usize>=0..2;data.slice(page)", "must be u32"),
        ("let page=1usize..;data.slice(page)", "must be u32"),
        ("let page=0u64..=2;data.slice(page)", "must be u32"),
        (
            "let page=0u32..2;let _=data.slice(page);data.slice(page)",
            "already been moved",
        ),
    ] {
        invalid(body, why);
    }
}

#[test]
fn bytes_and_vectors_accept_current_and_saved_range_bounds() {
    for ty in ["Bytes", "Vec<u32>"] {
        let body = r#"
            use core::ops::Bound::{Included,Excluded};
            #[contractimpl] impl Test {
                pub fn window(data:TYPE,start:u32,end:u32)->(TYPE,TYPE,TYPE,TYPE)
                    reads {} requires { start < end && end < data.len() }
                    ensures { result.0.len()==end-start && result.1.len()==end-start }
                    ensures { result.2.len()==end-start+1 && result.3.len()==end-start }
                {
                    let page=start..end;
                    let full=start..=end;
                    let edge=(Excluded(start), Included(end));
                    (data.slice(page), data.slice(edge), data.slice(full),
                        data.slice((Excluded(start), Included(end))))
                }
            }"#
        .replace("TYPE", ty);
        model(&body);
        assert!(rejected(
            &body.replace("result.3.len()==end-start", "result.3.len()==end-start+1")
        )
        .contains("ensures"));
    }
}

#[test]
fn borrowed_endpoints_named_pairs_and_unbounded_limits() {
    model(
        r#"
        use core::ops::{Bound, RangeInclusive};
        use core::ops::Bound::{Included, Excluded, Unbounded};
        #[contractimpl] impl Test {
            pub fn cut(data:Bytes,n:u32)->(u32,u32,u32,u32,u32)
                reads {} requires { n < data.len() }
                ensures {result.0==n && result.1==n && result.2==data.len()-n}
                ensures {result.3==data.len() && result.4==n+1}
            {
                let start=0u32;
                let pair:(Bound<&u32>,Bound<&u32>)=(Included(&start),Excluded(&n));
                let again=pair;
                let tail=(Bound::<u32>::Included(n),Unbounded);
                let all:(Bound<u32>,_)=(Unbounded::<u32>,Bound::<_>::Unbounded);
                (data.slice(pair).len(), Bytes::slice(&data,again).len(), data.slice(tail).len(),
                    data.slice(all).len(), data.slice(RangeInclusive::<u32>::new(0,n)).len())
            }
        }"#,
    );
}

#[test]
fn full_half_open_and_one_sided_spans_keep_type_and_copy_state() {
    model(
        r#"
        use core::ops::RangeFrom;
        #[contractimpl] impl Test {
            pub fn pages(data:Vec<u32>)->(u32,u32,u32,u32,u32)
                reads {} requires { data.len()>=3 }
                ensures {result.0==data.len() && result.1==3 && result.2==3}
                ensures {result.3==data.len()-1 && result.4==2}
            {
                let all=..;
                let prefix=..3;
                let rest:RangeFrom<u32>=1..;
                let through=..=1;
                (data.slice(all).len(),data.slice(prefix).len(),data.slice(prefix).len(),
                    data.slice(rest).len(),data.slice(through).len())
            }
        }"#,
    );
}

#[test]
fn range_inclusive_changes_upper_bound_only_after_exhaustion() {
    model(
        r#"
        #[contractimpl] impl Test {
            pub fn pages(data:Vec<u32>)->(u32,u32)
                reads {} requires { data.len()>=4 }
                ensures {result.0==2 && result.1==0}
            {
                let mut page=0u32..=3;
                let _=page.next();
                let _=page.next_back();
                let first=Vec::<u32>::slice(&data,page.clone());
                let _=page.next();
                let _=page.next_back();
                (first.len(),data.slice(page).len())
            }
        }"#,
    );
}

#[test]
fn bound_arguments_are_evaluated_once_left_to_right_even_for_copies() {
    let body = r#"
        use core::ops::Bound::{Included,Excluded};
        #[contractimpl] impl Test {
            pub fn once(data:Bytes)->(u32,u32)
                reads {} requires { data.len()>1 }
                ensures { result.0==12345 && result.1==3 }
            {
                let mut calls=0u32;
                let first=({calls+=1;data.clone()}).slice((
                    Excluded({calls=calls*10+2;0u32}),
                    Included({calls=calls*10+3;1u32})
                ));
                let pair=(Included({calls=calls*10+4;0u32}),Excluded({calls=calls*10+5;1u32}));
                let second=data.slice(pair);
                let third=data.slice(pair);
                (calls,first.len()+second.len()+third.len())
            }
        }"#;
    model(body);
    assert!(rejected(&body.replace("12345", "12354")).contains("ensures"));
}

#[test]
fn checked_shift_traps_before_slice_and_after_evaluating_the_pair() {
    let body = r#"
        use core::ops::Bound::{Excluded,Included,Unbounded};
        #[contractimpl] impl Test {
            pub fn after(data:Vec<u32>,n:u32)->Vec<u32>
                reads {} requires { n < data.len() } traps_if { n==u32::MAX }
                ensures {result.len()==data.len()-n-1}
            {data.slice((Excluded(n),Unbounded))}
            pub fn through(data:Bytes,n:u32)->Bytes
                reads {} requires { n < data.len() } traps_if { n==u32::MAX }
                ensures {result.len()==n+1}
            {data.slice((Unbounded,Included(n)))}
            pub fn before(data:Bytes,stop:bool)->u32
                reads {} requires {stop} traps_if {!stop} ensures {result==7}
            {
                let _=data.slice((Excluded(u32::MAX),Included({if stop{return 7u32;} 0u32})));
                0
            }
        }"#;
    model(body);
    let unchecked = body
        .replace("Excluded(n),Unbounded", "Included(0),Unbounded")
        .replace("result.len()==data.len()-n-1", "result.len()==data.len()");
    assert!(rejected(&unchecked).contains("traps_if"));
}

#[test]
fn explicit_bound_owners_preserve_their_generic_at_other_sdk_consumers() {
    model(
        r#"
        use alloc::collections::BTreeSet;
        #[contractimpl] impl Test {
            pub fn fixed(e:Env)->u64 reads {} ensures {result==7} {
                let keys=BTreeSet::from([1u32,2,3]);
                let n=#[bounded(3)] keys.range((core::ops::Bound::<u32>::Included(2),core::ops::Bound::Unbounded)).count();
                assert!(n==2);
                e.prng().gen_range::<u64>((core::ops::Bound::<u64>::Included(7),core::ops::Bound::Excluded::<u64>(8)))
            }
        }"#,
    );
}
