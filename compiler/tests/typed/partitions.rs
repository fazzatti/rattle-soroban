use crate::{diagnostic, model, proof_error};

#[test]
fn selection_at_the_ends_swaps_the_first_extremum_once() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut a=[6u32,3,3,5];
        let mut visited=0u32;
        let (lo,mid,hi)=a.select_nth_unstable_by(0,|x,y|{visited+=1;x.cmp(y)});
        lo.is_empty() && *mid==3 && hi[0]==6 && hi[1]==3 && hi[2]==5 && visited==3
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut a=[4u32,3,4,1];
        let mut visited=0u32;
        let (lo,mid,hi)=a.select_nth_unstable_by_key(3,|&x|{visited+=1;x});
        hi.is_empty() && *mid==4 && lo[0]==1 && lo[1]==3 && lo[2]==4 && visited==6
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==8}{
        let mut a=[8u32]; *a.select_nth_unstable(0).1
    }"#,
    );
}

#[test]
fn selection_keeps_comparison_order_ties_and_the_live_view_length() {
    let source = r#"#[contract]pub fn run(n:u32)->bool
        traps_if { n==0 || n>4 }
        ensures { result }
    {
        let mut row=[8u32,3,5,3];
        let mut trace=0u32;
        let view=&mut row[..n as usize];
        let pivot=*view.select_nth_unstable_by(0,|x,y|{
            trace=trace*100+*x*10+*y;
            x.cmp(y)
        }).1;
        let expected=match n { 1=>0u32, 2=>38, 3=>3853, _=>385333 };
        trace==expected && pivot==row[0] && row[2]==5 && row[3]==3 &&
            if n==1 { pivot==8 && row[1]==3 } else { pivot==3 && row[1]==8 }
    }"#;
    model(source);
    let why = proof_error(&source.replace("385333", "385335"));
    assert!(why.contains("ensures"), "{why}");
}

#[test]
fn reversed_ordering_arms_and_object_backed_keys_keep_the_full_comparator() {
    model(
        r#"
        use core::cmp::Ordering::{Equal,Greater,Less};
        #[contract]pub fn run()->bool ensures{result}{
            let mut small=[3u32,7,4];
            let high=*small.select_nth_unstable_by(0,|x,y|{
                if *x < *y { Greater } else if *x == *y { Equal } else { Less }
            }).1;
            let mut wide=[2i64,i64::MIN,i64::MAX];
            let low=*wide.select_nth_unstable_by(0,|x,y|x.cmp(y)).1;
            high==7 && small[1]==3 && low==i64::MIN && wide[1]==2
        }"#,
    );
}

#[test]
fn reversing_a_short_prefix_never_forms_an_inactive_index() {
    model(
        r#"#[contract]pub fn run(n:u32)->bool
        traps_if { n>4 }
        ensures { result }
        {
            let mut single=[n];
            let one=&mut single[..];
            one.reverse();
            let mut row=[1u32,2,3,4];
            let window=&mut row[..n as usize];
            window.reverse();
            let digits=row[0]*1000+row[1]*100+row[2]*10+row[3];
            single[0]==n && digits==match n { 2=>2134u32, 3=>3214, 4=>4321, _=>1234 }
        }"#,
    );
}

#[test]
fn selection_pieces_write_through_on_both_sides_of_the_pivot() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==467}{
        let mut row=[3u32,1,2];
        let (left,p,right)=row.select_nth_unstable(1);
        *p+=4; left[0]+=3; right.fill(7);
        row[0]*100+row[1]*10+row[2]
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut row=[5u32,3,2,4,1];
        let mut visits=0u32;
        let (_,center,_)=row.select_nth_unstable_by(2,|a,b|{visits+=1;b.cmp(a)});
        let value=*center;
        row.select_nth_unstable(2).0.reverse();
        assert!(row[0]==2 && row[1]==1);row.select_nth_unstable(2).2.reverse();
        let last=row.select_nth_unstable(4).1;
        *last+=8;
        value==3 && visits==6 && row[0]==1 && row[1]==2 && row[2]==3 && row[3]==4 && row[4]==13
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->u32 requires{n==4} ensures{result==82561}{
        let mut row=[8u32,6,5,2,1];
        let data=&mut row[1..n as usize];
        data.select_nth_unstable(1);
        row[0]*10000+row[1]*1000+row[2]*100+row[3]*10+row[4]
    }"#,
    );
}

#[test]
fn out_of_range_selection_traps_before_calling_the_callback() {
    for init in ["[1u32]", "[0u32;0]"] {
        let error = proof_error(&format!(
            "#[contract]pub fn run() reads{{}}{{let mut a={init};a.select_nth_unstable(1);}}"
        ));
        assert!(error.contains("No successful"), "{error}");
    }
}

#[test]
fn selection_needs_a_small_exclusive_owner_and_a_consistent_tuple() {
    for (fragment, reason) in [
        ("let a=[1u32];a.select_nth_unstable(0);", "mutable"),
        ("let mut a=[1u32;17];a.select_nth_unstable(0);", "16"),
        ("let mut a=[1u32];a.select_nth_unstable();", "index"),
        (
            "let mut a=[1u32];a.select_nth_unstable_by(0);",
            "comparator",
        ),
        (
            "let mut a=[1u32];a.select_nth_unstable_by(0,|x,y|x<y);",
            "Ordering",
        ),
        ("let mut a=[1u32];let (b,c)=a.select_nth_unstable(0);", "3"),
        (
            "let mut a=[1u32];let (b,b,_)=a.select_nth_unstable(0);",
            "distinct",
        ),
        (
            "let mut a=[1u32];let (b,c,d)=a.select_nth_unstable(0).unwrap();",
            "directly",
        ),
        ("let mut a=[1u32];let b=a.select_nth_unstable(0).3;", ".2"),
        (
            "let mut a=[1u32];let (_,v,_)=a.select_nth_unstable(0);a[0]=1;*v=7;",
            "borrowed",
        ),
    ] {
        let err = diagnostic(&format!("#[contract]pub fn run(){{{fragment}}}"));
        assert!(err.contains(reason), "{fragment} {err}");
    }
}

#[test]
fn checked_points_write_only_their_independent_indices() {
    model(
        r#"#[contract]pub fn run(n:u32)->bool requires{n<3} ensures{result}{
        let mut a=[2u32,4,1];
        let pair=[n as usize,(n as usize+1)%3];
        let [x,y]=a.get_disjoint_mut(pair).expect("cyclic neighbours");
        *x+=5;
        *y+=7;
        a[0]+a[1]+a[2]==19
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==154}{
        let mut a=[9u8,5,0];
        let [x,_,z]=a.get_disjoint_mut([0,1,2]).unwrap();
        *x=1;*z=4;
        a[0] as u32*100+a[1] as u32*10+a[2] as u32
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut a=[4u32,2];
        let Ok([x,y])=a.get_disjoint_mut([1,0])else{return false;};
        core::mem::swap(x,y);
        a[0]==2 && a[1]==4
    }"#,
    );
}

#[test]
fn interval_borrows_preserve_adjacency_inclusion_and_empty_ranges() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut row=[1u32,3,7,9];
        if let Ok([a,b])=row.get_disjoint_mut([2..4,0..2]){a.reverse();b.fill(5);}
        let [c,d]=row.get_disjoint_mut([1..=2,3..=3]).unwrap();
        c[0]+=1; d[0]+=2;
        row[0]==5 && row[1]==6 && row[2]==9 && row[3]==9
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut r=[7u32,9,3];
        r.get_disjoint_mut([0..2,2..2,2..3]).is_ok()
        && r.get_disjoint_mut([0..2,1..1]).is_err()
        && r.get_disjoint_mut([1..=1,1..=2]).is_err()
        && r.get_disjoint_mut([1..=usize::MAX]).is_err()
        && r.get_disjoint_mut([2..1]).is_err()
        && r.get_disjoint_mut([2..=1]).is_err()
        && r.get_disjoint_mut([3..3,3..3]).is_ok()
        && r.get_disjoint_mut([4..4]).is_err()
    }"#,
    );
}

#[test]
fn arguments_run_before_ordered_error_checks_but_failed_callbacks_do_not() {
    model(
        r#"use core::slice::GetDisjointMutError::{OverlappingIndices as Overlap,IndexOutOfBounds};
        #[contract]pub fn run()->bool ensures{result}{
        let mut row=[7u32,5];
        let mut calls=0u32;
        let code=match row.get_disjoint_mut([0,0,{calls+=1;3}]){
            Ok([a,_,b])=>{*a+=1;*b+=1;0u32},
            Err(IndexOutOfBounds)=>1,
            Err(Overlap)=>2,
        };
        let err=row.get_disjoint_mut([2,2]).unwrap_err();
        let flag=row.get_disjoint_mut([0;2]).is_err_and(|e|e==Overlap);
        calls==1 && code==2 && row[0]==7 && row[1]==5 && err==IndexOutOfBounds && flag
    }"#,
    );
    model(
        r#"use core::slice::GetDisjointMutError;
        #[contract]pub fn run()->bool ensures{result}{
        let mut row=[7u32,5,2];
        let err:GetDisjointMutError=row.get_disjoint_mut([0..1,0..3]).expect_err("intersecting");
        let good=row.get_disjoint_mut([2,1]).map(|[a,b]|{*a+=*b;*a}).unwrap();
        let skipped=row.get_disjoint_mut([1,1]).map(|[a,b]|{*a=0;*b=0;1u32}).unwrap_or(3);
        let bad=match row.get_disjoint_mut([0..3,2..5]){Ok(_)=>false,Err(c)=>c==GetDisjointMutError::IndexOutOfBounds};
        err==GetDisjointMutError::OverlappingIndices && good==7 && row[2]==7 && row[1]==5 && skipped==3 && bad
    }"#,
    );
}

#[test]
fn malformed_borrow_sets_are_diagnosed_before_lowering() {
    for (expr, reason) in [
        ("let [a,b]=v.get_disjoint_mut([0]).unwrap();", "expects 1"),
        ("let [a,a]=v.get_disjoint_mut([0,1]).unwrap();", "distinct"),
        (
            "let refs=v.get_disjoint_mut([0,1]).unwrap();",
            "array pattern",
        ),
        (
            "let [a,b]=v.get_disjoint_mut([0,1]).unwrap()else{return;};",
            "directly",
        ),
        ("let _=v.get_disjoint_mut().is_ok();", "expects 1"),
        ("let _=v.get_disjoint_mut([..1,1..2]).is_ok();", "endpoints"),
        ("let _=v.get_disjoint_mut([1..2,1]).is_ok();", "same range"),
        (
            "let _=v.get_disjoint_mut([1..2,1..=2]).is_ok();",
            "same range",
        ),
        ("let _=v.get_disjoint_mut(true).is_ok();", "fixed array"),
        ("let _=v.get_disjoint_mut([0;17]).is_ok();", "16"),
        ("let _=v.get_disjoint_mut::<_,2>([1,2]).is_ok();", "infer"),
        ("let _=v.get_disjoint_mut([0]).map(test);", "inline closure"),
        (
            "let _=v.get_disjoint_mut([0]).map(move |[a]|*a);",
            "ordinary",
        ),
        (
            "if let Ok([x])|Ok([x])=v.get_disjoint_mut([0]){*x=1;}",
            "alternativ",
        ),
        (
            "let e=v.get_disjoint_mut([2]).unwrap_err();let _=match e{Bad::Key=>1,_=>2};",
            "GetDisjointMutError variant",
        ),
        (
            "let [x,_]=v.get_disjoint_mut([0,1]).unwrap();v.reverse();*x=0;",
            "borrowed",
        ),
    ] {
        let e = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut v=[1u32,2];{expr}}}"
        ));
        assert!(e.contains(reason), "{expr} {e}");
    }
}

#[test]
fn disjoint_errors_stay_local_and_large_argument_lists_fail_closed() {
    let err = diagnostic(
        r#"#[contract]pub struct C;#[contractimpl]impl C{
        pub fn run(e:Env){let mut a=[2u32];let err=a.get_disjoint_mut([1]).unwrap_err();
            e.storage().instance().set(&1u32,&err);
        }
    }"#,
    );
    assert!(err.contains("GetDisjointMutError is local"), "{err}");
    let many = ["0..1"; 17].join(",");
    let err = diagnostic(&format!(
        "#[contract]pub fn run(){{let mut a=[1u32];let _=a.get_disjoint_mut([{many}]).is_ok();}}"
    ));
    assert!(err.contains("16"), "{err}");
}

#[test]
fn language_guide_splits_and_exchanges() {
    model(
        r#"#[contract]pub fn peaks()->u32 ensures{result==6}{
        let samples=[2u32,4,0,2];
        samples.split(|x|*x==0).map(|run|run.iter().copied().max().unwrap_or(0)).sum()
    }"#,
    );
    model(
        r#"#[contract]pub fn exchange(i:u32,j:u32)->Option<u32> requires{i==2 && j==0} ensures{result==Some(7u32)}{
        let mut row=[3u32,5,7];
        let Ok([x,y])=row.get_disjoint_mut([i as usize,j as usize])else{return None;};
        core::mem::swap(x,y);Some(row[0])
    }"#,
    );
}

#[test]
fn tuple_projection_and_unwrapped_disjoint_borrows_have_value_semantics() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut data=[8u32,4,6];
        let count=data.select_nth_unstable(1).0.len();
        let [first,last]=data.get_disjoint_mut([0,2]).expect("valid");
        *first=9;
        *last=10;
        count==1 && data[0]==9 && data[2]==10
    }"#,
    );
    model(
        r#"use core::slice::GetDisjointMutError;
        #[contract]pub fn run()->bool ensures{result}{
          let mut v=[7u32,9];
          let a=v.get_disjoint_mut([4]).unwrap_err();
          a==GetDisjointMutError::IndexOutOfBounds
        }"#,
    );
    for (stmt, msg) in [
        ("let _=v.select_nth_unstable(1).4;", "use .0"),
        (
            "let a=match v.get_disjoint_mut([0,1]){Ok(x)=>true,_=>false};",
            "array pattern",
        ),
        (
            "let [a,b]=v.get_disjoint_mut([0,1]).unwrap::<u32>();",
            "directly",
        ),
        (
            "let [a,b]=Some([1u32,2]).unwrap();let _=a+b;let _=bogus;",
            "bogus",
        ),
        (
            "let s=Some([1u32,2]);let [a,b]=s.unwrap();let _=a+b;let _=bogus;",
            "bogus",
        ),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut v=[7u32,9];{stmt}}}"
        ));
        assert!(err.contains(msg), "{err}");
    }
}

#[test]
fn disjoint_wildcards_discard_the_borrow_without_mutating_an_error_target() {
    model(
        r#"use core::slice::GetDisjointMutError;
        #[contract]pub fn run()->bool ensures{result}{
            let mut row=[7u32,5];
            let updated=match row.get_disjoint_mut([0,1]){
                Ok([a,b])=>{*a+=*b;true},
                _=>false,
            };
            let rejected=match row.get_disjoint_mut([1,1]){
                Err(GetDisjointMutError::OverlappingIndices)=>true,
                _=>false,
            };
            updated && rejected && row[0]==12 && row[1]==5
        }"#,
    );
}

#[test]
fn failed_or_ignored_disjoint_mutable_borrows_leave_the_input_free() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
            let mut row=[7u32,5];
            let full=match row.get_disjoint_mut([0,1]){ Ok(_)=>true,Err(_)=>false };
            let repeated=match row.get_disjoint_mut([0,0]){ Ok(_)=>false,Err(_)=>true };
            row[1]+=row[0];
            full && repeated && row[1]==12
        }"#,
    );
}
