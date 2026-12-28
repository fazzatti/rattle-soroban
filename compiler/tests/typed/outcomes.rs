use crate::{diagnostic, model, proof_error};

#[test]
fn immediate_result_projections_never_duplicate_or_skip_the_payload() {
    model(
        r#"#[contract] pub fn run(n:u32)->u32 ensures{result==4}{
            let mut count=0u32;
            let a=Result::<u32,bool>::Ok({count+=1; n}).ok();
            let b=Result::<u32,bool>::Ok({count+=1; n}).err();
            let c=Result::<bool,u32>::Err({count+=1; n}).ok();
            let d=Result::<bool,u32>::Err({count+=1; n}).err();
            if a==Some(n) && b.is_none() && c.is_none() && d==Some(n) {
                count
            } else {0}
        }"#,
    );
    for discarded in [
        "Result::<u32,u32>::Err(7u32/n).ok()",
        "Result::<u32,u32>::Ok(7u32/n).err()",
    ] {
        let source = format!(
            "#[contract] pub fn run(n:u32)->Option<u32> traps_if{{n==0}} ensures{{result.is_none()}} {{{discarded}}}"
        );
        model(&source);
        let unexpected = proof_error(&source.replace("7u32/n", "n"));
        assert!(unexpected.contains("run"), "{unexpected}");
    }
}

#[test]
fn immediate_result_projections_respect_sentinels_and_nonliteral_status() {
    model(
        r#"#[contract] pub fn run(n:u32,b:bool)->bool ensures{result}{
            let some=Result::<Option<u32>,u32>::Ok(None).ok();
            let nested=Result::<u32,Option<u32>>::Err(None).err();
            let chosen:Result<u32,u32>=if b{Ok(n)}else{Err(n)};
            let x=chosen.ok();
            let y=chosen.err();
            some.is_some() && some.unwrap().is_none() &&
            nested.is_some() && nested.unwrap().is_none() &&
            (if b{x==Some(n) && y.is_none()}else{x.is_none() && y==Some(n)})
        }"#,
    );
    model(
        r#"use core::num::IntErrorKind;
        #[contract] pub fn parse()->bool ensures{result}{
            u32::from_str_radix("3f",16).ok()==Some(63u32) &&
            u32::from_str_radix("3f",16).err().is_none() &&
            u32::from_str_radix("ffg",16).ok().is_none() &&
            u32::from_str_radix("ffg",16).err().unwrap().kind()==&IntErrorKind::InvalidDigit
        }"#,
    );
}

#[test]
fn none_and_a_present_empty_value_are_distinct_inside_a_method() {
    model(
        r#"#[contract] pub fn test(a:bool,b:Option<u32>)->(bool,bool,Option<u32>)
        ensures {result.0==a && result.1==!a}
        ensures {result.2==if a {b} else {None}}
    {
        let x:Option<Option<u32>>=if a {Some(b)} else {None};
        (x.is_some(),x.is_none(),x.flatten())
    }"#,
    );
    model(
        r#"#[contract] pub fn test(a:bool)->bool ensures {result==a} {
        let mut x:Option<Option<u32>>=Some(None);
        let old=x.take();
        if a { x.insert(old.unwrap()); }
        match x {Some(v)=>v.is_none(),None=>false}
    }"#,
    );
    model(
        r#"#[contract] pub fn test(a:bool)->bool ensures {result==a} {
        let x=a.then_some(());
        let y=a.then(|| ());
        x.is_some() && y.is_some()
    }"#,
    );
    model(
        r#"#[contract] pub fn test(a:Option<u32>)->bool ensures {result==a.is_some()} {
        let x=a.map(|_| ());
        x.is_some()
    }"#,
    );
    model(
        r#"#[contract] pub fn test(a:Option<u32>)->Option<u32> ensures {result==a} {
        a.map(|x| Some(x)).flatten()
    }"#,
    );
}

#[test]
fn ordinary_local_errors_can_be_inspected_and_recovered_before_the_abi() {
    model(
        r#"#[contract] pub fn test(a:Option<u32>)->u32 ensures {result==a.unwrap_or(9)} {
        let r:Result<u32,u32>=a.ok_or(8);
        r.map_err(|x| x+1).unwrap_or_else(|n|n)
    }"#,
    );
    model(
        r#"#[contract] pub fn test(b:bool)->(bool,bool,u32) ensures {result.0==b && result.1==!b}
        ensures { result.2==if b { 3u32 }else{8u32} }
    {
        let r:Result<u32,u32>=if b { Ok(3) }else{ Err(8) };
        let v=if r.is_ok(){r.expect("ok")}else{r.expect_err("err")};
        (r.is_ok(),r.is_err(),v)
    }"#,
    );
    model(
        r#"#[contract] pub fn test(a:Option<u32>)->u32 ensures {result==a.unwrap_or(0)} {
        let x=(0u32..2).map(|_|a).last().unwrap_or_default();
        x.ok_or_else(|| true).unwrap_or_default()
    }"#,
    );
}

#[test]
fn transpose_preserves_none_and_both_result_variants() {
    model(
        r#"#[contracterror] enum Reject { Missing=4 }
    #[contract] pub fn test(a:Option<u32>,b:bool)->u32
    ensures {result==if b{a.unwrap_or(42)}else{6u32}}
    {
        let v:Result<Option<u32>,Reject>=if b { Ok(a) }else{ Err(Reject::Missing) };
        let x:Option<Result<u32,Reject>>=v.transpose();
        x.transpose().unwrap_or(Some(6)).unwrap_or(42)
    }"#,
    );
    model(
        r#"#[contract] pub fn test(a:bool,b:bool)->u32
    ensures {result==if a{if b{2u32}else{3u32}}else{4u32}}
    {
        let x:Option<Result<u32,u32>>=if a{Some(if b{Ok(2)}else{Err(3)})}else{None};
        match x.transpose() { Ok(v)=>v.unwrap_or(4),Err(n)=>n }
    }"#,
    );
    model(
        r#"#[contracterror] enum Reject { Missing=4 }
    #[contract] pub fn test(a:bool,b:bool)->u32
    ensures {result==if a{if b{1u32}else{2u32}}else{3u32}}
    {
        let x:Option<Result<(),Reject>>=if a{Some(if b{Ok(())}else{Err(Reject::Missing)})}else{None};
        match x.transpose() { Ok(v)=>if v.is_some(){1u32}else{3u32},Err(_)=>2u32 }
    }"#,
    );
}

#[test]
fn nested_failures_propagate_on_the_correct_layer() {
    model(
        r#"#[contracterror] enum Fault { Outer=7, Inner=11 }
    #[contract] pub fn f(a:bool,b:bool)->u32
    ensures {result==if a{if b{1u32}else{2u32}}else{3u32}}
    {
        let t:Result<Result<u32,Fault>,Fault>=if a {
            Ok(if b {Ok(1)} else {Err(Fault::Inner)})
        } else { Err(Fault::Outer) };
        match t.flatten() {Ok(n)=>n,Err(e)=>if e==Fault::Inner{2u32}else{3u32}}
    }"#,
    );
    model(
        r#"#[contract] pub fn f(a:bool)->u32 ensures {result==if a{1u32}else{7u32}} {
        let r:Result<(),u32>=if a{Ok(())}else{Err(7)};
        let inside=Some(r).map(|x| -> Result<u32,u32> { x?; Ok(1) }).unwrap();
        inside.unwrap_or_else(|n|n)
    }"#,
    );
    assert!(proof_error(
        r#"#[contract] pub fn bad()->bool ensures {result} {
        let n:Option<Option<u32>>=Some(None);
        n.flatten().is_some()
    }"#
    )
    .contains("bad"));
}

#[test]
fn optional_and_result_iteration_are_single_pass() {
    model(
        r#"#[contract] pub fn f(a:Option<u32>)->u32 ensures {result==a.unwrap_or(0)} {
        a.iter().copied().sum()
    }"#,
    );
    model(
        r#"#[contract] pub fn f(a:Option<u32>)->u32 ensures {result==a.unwrap_or(0)} {
        let r:Result<u32,bool>=a.ok_or(false);
        let mut n=0u32;
        for x in r.iter() {n+=*x;}
        n
    }"#,
    );
    model(
        r#"#[contract] pub fn f(a:bool)->bool ensures {result==a} {
        let result_of_loop:Option<()>=(0..3).try_for_each(|_|a.then_some(()));
        result_of_loop.is_some()
    }"#,
    );
}

#[test]
fn incompatible_containers_are_rejected() {
    for (e, want) in [
        ("a.transpose()", "nested Option or Result"),
        ("Some(a).transpose()", "Option of Result"),
        ("Some(a.ok_or(true)).flatten()", "two Options"),
        ("Some(a).unwrap_err()", "no error payload"),
        ("Some(a).unknown()", "local SDK result"),
        ("Some(a).unwrap_or(true)", "expected Option"),
    ] {
        let err = diagnostic(&format!(
            "#[contract] pub fn test(a:Option<u32>){{let _={e};}}"
        ));
        assert!(err.contains(want), "{e}: {err}");
    }
}

#[test]
fn explicit_type_arguments_work_on_variants_and_enum_paths() {
    model(
        r#"#[contract] pub fn typed(n:u32)->u32 ensures { result == n } {
        let empty=Option::<u32>::None;
        let amount=Option::<u32>::Some(n);
        let missing=None::<u32>;
        let first=Ok::<_,bool>(n);
        let second=Result::<u32,_>::Err(false);
        let other:Result<u32,bool>=Result::Ok::<_,_>(n);
        let qualified:Option<u32>=core::option::Option::None;
        let expected=core::result::Result::Ok::<u32,bool>(n);
        match first.and(second).or(other).or(expected) {
            Result::Ok(x) => match empty.or(amount).or(missing).or(qualified) {
                Option::Some(v)=>if x==v { x } else { 0 },
                Option::None => 0,
            },
            Result::Err(_) => 0,
        }
    }"#,
    );
    model(
        r#"#[contract] pub fn unit(a:bool)->bool ensures { result == !a } {
        let r:Result<u32,()>=if a { Ok(2) } else { Err(()) };
        if r.is_err() { let _:()=r.unwrap_err(); true } else { false }
    }"#,
    );
    model(
        r#"#[contract] pub fn names()->u32 ensures {result==4} {
        let y:Result<u32,u32>=core::result::Result::Err(4);
        match y {Ok(v)=>v,Err(n)=>n}
    }"#,
    );
}

#[test]
fn explicit_variant_types_never_suppress_payload_or_result_checks() {
    for (e, wanted) in [
        ("Some::<u32>(true)", "expected U32"),
        ("Ok::<u32,_>(1)", "cannot infer"),
        ("Option::<u32>::Some::<u32>(3)", "either"),
        ("Ok::<u32>(4)", "2 arguments"),
        ("Some::<3>(4)", "type parameters"),
        ("None::<u32>()", "use None"),
        ("Ok::<u32,bool>", "use None"),
        ("Some::<Missing>(1)", "expected"),
        ("Some::<u32>()", "1 arguments"),
    ] {
        let err = diagnostic(&format!("#[contract] pub fn wrong(){{let _={e};}}"));
        assert!(err.contains(wanted), "{e}: {err}");
    }
}

#[test]
fn guarded_payloads_do_not_gain_a_second_numeric_identity() {
    let source = model(
        r#"use core::num::{NonZeroU32,NonZeroU64};
      #[contract]pub fn run(n:u64,k:u32)->u64 requires{k>0} traps_if{k==0}
        ensures{result==n/(k as u64)}{
        let d=NonZeroU32::new(k).unwrap();
        n/NonZeroU64::from(d)
    }"#,
    );
    assert!(source.contains("claim_run_0"));
    assert!(!source.contains("v1: u64"), "{source}");
    model(
        r#"#[contract]pub fn run(n:u32,b:bool,c:bool)->u32
        ensures{result==if b && c {n} else {17}}{
        let first=if b{Some(n)}else{None};
        let second=if c{first}else{None};
        second.unwrap_or(17)
    }"#,
    );
    assert!(proof_error(
        r#"#[contract]pub fn run(n:u32,b:bool)->u32
        ensures{result==n}{
        let x=if b{Some(n)}else{Some(19)};
        x.unwrap()
    }"#
    )
    .contains("run"));
}
