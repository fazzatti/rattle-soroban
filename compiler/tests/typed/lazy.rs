use crate::{diagnostic, model, proof_error};

#[test]
fn extrema_keep_the_first_minimum_and_the_last_maximum_and_cache_keys() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==4183}{
        let a=[1u32,8,3,6];
        let mut hits=0u32;
        let low=a.into_iter().min_by_key(|x|{hits+=1;*x%2}).unwrap();
        let high=a.into_iter().max_by_key(|v|*v%2).unwrap();
        let first=a.into_iter().min_by(|x,y|x.cmp(y)).unwrap();
        let last=a.into_iter().max_by(|x,y|x.cmp(y)).unwrap();
        assert!(first==1 && last==8);
        hits*1000+first*100+low*10+high
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==1}{
        let mut hits=0u32;
        let empty=(0u32..0).min_by_key(|v|{hits+=1;*v});
        let one=(3u32..4).max_by_key(|v|{hits+=1;*v});
        assert!(empty.is_none() && one==Some(3u32));
        hits
    }"#,
    );
}

#[test]
fn sorted_short_circuits_and_uses_the_correct_callback_depth() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==3}{
        let mut calls=0u32;
        let a=[1u32,2,0,5];
        assert!(!a.iter().is_sorted_by_key(|n|{calls+=1;*n}));
        assert!(a.iter().take(2).is_sorted_by(|x,y|**x<=**y));
        assert!(!a.into_iter().is_sorted());
        assert!((1u32..1).is_sorted());
        calls
    }"#,
    );
}

#[test]
fn reverse_position_indexes_the_original_traversal_and_preserves_callback_order() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{ result==4312 }{
        let a=[1u32,4,3,4];
        let mut seen=0u32;
        let i=a.iter().rposition(|&n|{seen=seen*10+n;n==3}).unwrap();
        let b=a.into_iter().rfind(|v|*v==1).unwrap();
        assert!(a.into_iter().nth_back(2)==Some(4u32));
        let z=a.iter().enumerate().rev().next().unwrap();
        assert!(z.0==3 && z.1==4);
        seen*100+b*10+i as u32
    }"#,
    );
}

#[test]
fn size_hints_never_execute_a_callback_or_force_a_conversion() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==62}{
        let mut calls=0u32;
        let (lo,hi)=(-3i32..3).inspect(|_|{calls+=1;}).size_hint();
        let (a,b)=(0u32..11).skip(3).step_by(3).take(2).size_hint();
        assert!(lo==hi.unwrap() && a==b.unwrap() && calls==0);
        let (x,y)=[1u32,2,3].iter().filter(|_|false).size_hint();
        assert!(x==0 && y.unwrap()==3);
        lo as u32*10+a as u32
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==13}{
        let x=Some(6u32);
        let a=x.iter().len();
        let b=(0u8..=255u8).step_by(32).len();
        let c=(1u32..7).zip(2u32..6).len();
        let d=(4u32..2).skip(10).len();
        let e=(0u32..0).step_by(2).len();
        (a+b+c+d+e) as u32
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==4294967295}{
        (-2147483648i32..2147483647i32).len() as u32
    }"#,
    );
}

#[test]
fn comparisons_consume_only_the_common_prefix_and_one_distinguishing_element() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==12}{
        let mut a=0u32;
        let mut b=0u32;
        let less=(2u32..3).inspect(|_|{a+=1;}).lt((2u32..5).inspect(|_|{b+=1;}));
        assert!(less && (2u32..5).gt(2u32..3));
        assert!((0u32..2).cmp([0u32,1]).is_eq());
        assert!((0u32..2).partial_cmp([0u32,2]).unwrap().is_lt());
        assert!((0u32..2).eq(0u32..2) && (1u32..3).ne(0u32..2));
        assert!((0u32..2).le([0u32,1]) && (0u32..2).ge([0u32,1]));
        a*10+b
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==11}{
        let mut a=0u32;
        let mut b=0u32;
        let mismatch=(0u32..3).inspect(|_|{a+=1;}).ne((2u32..6).inspect(|_|{b+=1;}));
        assert!(mismatch);
        a*10+b
    }"#,
    );
}

#[test]
fn partition_and_unzip_preserve_order_and_tuple_element_types() {
    model(
        r#"use alloc::vec::Vec;
    #[contract]pub fn test()->u32 ensures{result==3042}{
        let (evens,odds)=(0u32..5).partition::<Vec<_>,_>(|&x|x%2==0);
        let (a,b)=#[bounded(2)] odds.into_iter().map(|x|(x,(x+1) as u8)).unzip::<_,_,Vec<_>,Vec<_>>();
        assert!(evens.len()==3 && evens[1]==2);
        a[1]*1000+b[1] as u32*10+b[0] as u32
    }"#,
    );
    model(
        r#"use alloc::vec::Vec;
    #[contract]pub fn test()->u32 ensures{result==4}{
        let pair:(Vec<u32>,Vec<u32>)=(0u32..4).partition(|v|*v!=3);
        (pair.0.len()+pair.1.len()) as u32
    }"#,
    );
}

#[test]
fn scan_carries_private_state_and_stops_at_the_first_none() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==310}{
        let mut seen=0u32;
        let sum=(1u32..6).inspect(|_|{seen+=1;})
            .scan(0u32,|s:&mut u32,x|{*s+=x;(*s<=6).then_some(*s)})
            .sum::<u32>();
        assert!(seen==4);
        let update=|s:&mut u32,x:u32|{*s+=x;Some(*s)};
        let v=(1u32..3).scan(0u32,update).last().unwrap();
        v*100+sum
    }"#,
    );
}

#[test]
fn flatten_preserves_inner_order_and_skips_empty_intervals() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==2132}{
        [1u32,2].into_iter().flat_map(|i|[i+1,i]).fold(0u32,|s,x|s*10+x)
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==4321}{
        [[1u32,2],[3u32,4]].iter().flatten().rev().fold(0u32,|s,x|s*10+*x)
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==124}{
        (1u32..5).map(|n|(n!=3).then_some(n)).flatten().fold(0u32,|s,x|s*10+x)
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==1223}{
        #[bounded(4)]
        (1u32..3).flat_map(|n|n..=n+1).fold(0u32,|s,x|s*10+x)
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==21}{
        #[bounded(4)]
        (0u32..3).flat_map(|n|1u32..n+1).rev().take(2).fold(0u32,|s,x|s*10+x)
    }"#,
    );
}

#[test]
fn cycle_restores_the_start_without_rerunning_the_source_expression() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==12121}{
        let mut calls=0u32;
        let s=({calls+=1;1u32}..3).cycle().take(5).fold(0u32,|s,n|s*10+n);
        assert!(calls==1 && (0u32..0).cycle().take(2).next().is_none());
        s
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==121}{
        let mut n=0u32;
        (0u32..2).map(move |_|{n+=1;n}).cycle().take(3).fold(0u32,|s,x|s*10+x)
    }"#,
    );
}

#[test]
fn named_peekable_iterators_share_a_cursor_across_multiple_consumers() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==4129}{
        let mut calls=0u32;
        let mut it=(1u32..5).inspect(|_|{calls+=1;}).peekable();
        let a=it.peek().copied().unwrap();
        let b=it.peek().cloned().unwrap();
        assert!(a==b && it.len()==4);
        let n=it.next().unwrap();
        let v=it.by_ref().take(1).sum::<u32>();
        assert!(it.len()==2 && n==1);
        let last=it.fuse().sum::<u32>();
        calls*1000+a*100+v*10+last+2
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==322}{
        let mut it=(0u32..4).filter(|n|*n%2==1);
        let a=it.by_ref().next().unwrap();
        let mut b=0u32;
        for x in it{b+=x;}
        let k=(1u32..3).peekable().peek().copied().unwrap();
        b*100+(a+k)*10+2
    }"#,
    );
    let msg = proof_error(
        r#"#[contract]pub fn test()->u32 ensures{result==4}{
        (0u32..3).map(|n|n%2).max_by_key(|v|*v).unwrap()
    }"#,
    );
    assert!(msg.contains("result"), "{msg}");
}

#[test]
fn unsupported_adapter_combinations_fail_with_the_source_operator() {
    for (body, why) in [
        (
            "let it=(1u32..=3).filter(|_|true); let a=it.size_hint();",
            "usize size hint",
        ),
        (
            "let a=(1u32..4).filter(|_|true).len();",
            "exact guest length",
        ),
        (
            "let a=(1u32..4).scan(1u32,|s,x|x).sum::<u32>();",
            "scan needs",
        ),
        (
            "let a=(1u32..4).flat_map(|x|x..).count();",
            "both endpoints",
        ),
        ("let a=(1u32..4).flatten(1).count();", "flatten()"),
        ("let a=(1u32..4).cycle(1).count();", "cycle needs"),
        ("let a=(1u32..4).eq(1i32..4);", "matching item types"),
        ("let a=(1u32..4).unzip();", "unzip needs pairs"),
        (
            "let a=(1u32..4).partition::<alloc::vec::Vec<i32>,_>(|_|true);",
            "matching elements",
        ),
        ("let (a,b)=(1u32..4).map(|x|x);", "bind an iterator"),
        (
            "let result=(1u32..4).map(|x|x);",
            "inferred iterator binding",
        ),
        (
            "let a=(1u32..4).fuse();let b=a.next_back();",
            "traverse a named iterator",
        ),
        ("let a=(1u32..4).peek();", "peek needs"),
        (
            "let a=(1u32..4).collect::<alloc::vec::Vec<u32>,_>();",
            "collect into",
        ),
    ] {
        let msg = diagnostic(&format!("#[contract]pub fn test(){{{body}}}"));
        assert!(msg.contains(why), "{body}: {msg}");
    }
}

#[test]
fn flat_map_accepts_a_captured_projection() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==10}{
        let offset=2u32;
        let f=|x:u32| [x,x+offset];
        let project=f;
        (1u32..3).flat_map(project).sum::<u32>()
    }"#,
    );
}

#[test]
fn failed_projections_are_checked_even_for_an_empty_source() {
    for (call, reason) in [
        ("scan(1u32,|s,x|Some(unknown)).count()", "unknown"),
        ("partition::<alloc::vec::Vec<_>,_>(|_|1u32)", "Bool"),
        (
            "partition::<alloc::vec::Vec<_>>(|_|true)",
            "matching elements",
        ),
        ("flat_map(|_|missing).count()", "missing"),
        ("min_by_key(|_|key)", "key"),
        ("max_by(|_,_|true)", "Ordering"),
        ("is_sorted_by_key(|_|key)", "key"),
        ("is_sorted_by(|_,_|3u32)", "Bool"),
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn test(){{let value=(0u32..0).{call};}}"
        ));
        assert!(msg.contains(reason), "{call}: {msg}");
    }
}

#[test]
fn large_ranges_and_chains_saturate_the_lower_bound_and_drop_the_upper_at_overflow() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==10}{
        let (lo,hi)=(0u32..=u32::MAX).size_hint();
        assert!(lo==usize::MAX && hi.is_none());
        let (x,y)=(-5i64..3i64).chain(4i64..6i64).size_hint();
        assert!(x==y.unwrap());
        x as u32
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==0}{
        let (a,b)=(0u64..4294967296).skip(1).step_by(2).size_hint();
        assert!(a==2147483647 && b.is_none());
        let (c,d)=(0u32..u32::MAX).chain(0u32..1).size_hint();
        assert!(c==usize::MAX && d.is_none());
        let (x,y)=(u128::MAX..1u128).size_hint();
        assert!(y.unwrap()==0);
        x as u32
    }"#,
    );
}
#[test]
fn derived_size_hints_preserve_the_hosts_and_callers_state() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==9}{
        let mut visits=0u32;
        let (a,b)=(1u32..3).inspect(|_|{visits+=1;}).cycle().take(3).size_hint();
        assert!(visits==0 && a==b.unwrap());
        let (c,d)=(0u32..3).flat_map(|i|[i,i+1]).size_hint();
        let (e,f)=(0u32..4).zip(0u32..7).filter(|_|true).size_hint();
        assert!(c==d.unwrap() && e==0 && f.unwrap()==4);
        let (g,h)=(0u32..3).flat_map(|v|0u32..v).size_hint();
        assert!(g==0 && h.is_none());
        let (l,u)=(0u32..2).flat_map(|n|[n;0]).size_hint();
        assert!(l==0 && u.unwrap()==0);
        (a+c) as u32
    }"#,
    );
    let nested = ".cycle()".repeat(18);
    let err = diagnostic(&format!(
        "#[contract]pub fn test(){{let v=(1u32..3){nested}.next();}}"
    ));
    assert!(err.contains("cycle expands"), "{err}");
}

#[test]
fn reversed_offsets_trim_only_the_required_suffix() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==432}{
        let mut left=0u32;
        let a=(1u32..5).inspect(|_|left+=1).take(3).rev().take(2).fold(0u32,|s,x|s*10+x);
        assert!(left==3);
        let mut right=0u32;
        let b=(1u32..5).inspect(|_|right+=1).skip(3).rev().next().unwrap();
        assert!(right==1);
        let empty=(1u32..5).inspect(|_|right+=1).take(0).rev().count();
        assert!(empty==0 && right==1);
        b*100+a
    }"#,
    );
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==531}{
        assert!((0u32..0).step_by(2).rev().count()==0);
        (1u32..7).step_by(2).rev().fold(0u32,|s,n|s*10+n)
    }"#,
    );
}
#[test]
fn reverse_zip_discards_an_unpaired_suffix_on_either_side() {
    model(
        r#"#[contract]pub fn test()->u32 ensures{result==3827}{
        let mut visits=0u32;
        let a=(2u32..4).zip((7u32..10).inspect(|_|visits+=1)).rev().fold(0u32,|s,(x,y)|s*100+x*10+y);
        assert!(visits==3);
        let mut other=0u32;
        let b=(7u32..10).inspect(|_|other+=1).zip(2u32..4).rev().take(0).count();
        assert!(other==0 && b==0);
        a
    }"#,
    );
}

#[test]
fn rejected_pulls_keep_the_item_and_do_not_refire_the_projection() {
    let body = r#"#[contract] pub fn check()->bool ensures{result}{
        let mut visits=0u32;
        let mut polls=0u32;
        let mut q=(10u32..12).inspect(|_|{visits+=1;}).peekable();
        let miss=q.next_if(|_|{polls+=1;false});
        let wrong=q.next_if_eq(&11);
        let peek=q.peek().copied();
        let size=q.len();
        if let Some(v)=q.peek_mut(){*v+=4;}
        let hit=q.next_if_eq(&14u32);
        let last=q.next_if(|&v|{polls+=1;v==11});
        let none=q.next_if(|_|{polls+=10;true});
        let mut probes=0u32;
        let empty=q.next_if_eq(&{probes+=1;0});
        visits==2 && polls==2 && size==2 && probes==1 && q.len()==0 &&
        miss.is_none() && wrong.is_none() && peek==Some(10u32) && hit==Some(14u32) &&
        last==Some(11u32) && none.is_none() && empty.is_none()
    }"#;
    model(body);
    assert!(proof_error(&body.replace("polls==2", "polls==3")).contains("check"));
}

#[test]
fn transformed_rejections_requeue_the_returned_or_edited_item() {
    model(
        r#"#[contract] pub fn run()->bool ensures{result}{
        let mut q=[9u32,8].into_iter().peekable();
        let a=q.next_if_map::<u64>(|v|Err(v+2));
        let b:Option<u64>=q.next_if_map_mut(|v|{*v+=4;None});
        let v=q.peek().copied();
        let c=q.next_if_map::<u64>(|v|Ok(v as u64));
        let d=q.next_if_map_mut::<u64>(|slot|{*slot-=1;Some(*slot as u64)});
        a.is_none() && b.is_none() && v==Some(15u32) && c==Some(15u64) && d==Some(7u64) &&
        q.peek_mut().is_none()
    }"#,
    );
}

#[test]
fn temporary_and_mapped_peeks_have_their_own_slots() {
    model(
        r#"#[contract] pub fn run()->bool ensures{result}{
        let mut q=(1u32..4).peekable();
        let changed=q.peek_mut().map(|v|{*v+=1;*v});
        changed==Some(2u32)&&q.next()==changed
    }"#,
    );
    model(
        r#"#[contract] pub fn temp()->bool ensures{result}{
        let before=(0u32..2).peekable().next_if_eq(&0u32);
        before==Some(0u32)
    }"#,
    );
}

#[test]
fn conditional_pull_parameters_do_not_erase_the_input_type_or_loan() {
    for (tail, need) in [
        ("let _=q.next_if_eq(1);", "shared reference"),
        ("let _=q.next_if_eq();", "next_if_eq"),
        ("let _=q.next_if::<u32>(|_|true);", "type arguments"),
        ("let _=q.next_if_map(|n|n);", "a Result"),
        ("let _=q.next_if_map(|v|Some(v));", "a Result"),
        ("let _=q.next_if_map_mut(|v|*v);", "an Option"),
        (
            "let _=q.next_if_map_mut(|v|Ok::<u32,u32>(*v));",
            "an Option",
        ),
        ("let _=q.next_if(|_|q.next().is_some());", "borrowing"),
        ("let _=q.next_if(|_|q.peek().is_some());", "borrowing"),
        ("let x=q.peek_mut().unwrap();let _=q.next();*x=3;", "borrow"),
    ] {
        let message = diagnostic(&format!(
            "#[contract] pub fn bad(){{let mut q=(1u32..4).peekable();{tail}}}"
        ));
        assert!(message.contains(need), "{tail}: {message}");
    }
    for (source, expected) in [
        ("let _=(1u32..3).next_if_eq(&1);", "peekable"),
        (
            "let mut q=[1u32].iter().peekable();let _=q.peek_mut().is_some();",
            "copy",
        ),
        ("let _=7u32.next_if(|_|true);", "next_if"),
    ] {
        let error = diagnostic(&format!("#[contract] pub fn bad(){{{source}}}"));
        assert!(error.contains(expected), "{error}");
    }
}
