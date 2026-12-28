use crate::{diagnostic, model, proof_error};

#[test]
fn inclusive_ranges_finish_at_the_last_machine_word() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==6 } {
        let mut n=0u32;
        for _ in 4294967293u32..=4294967295u32 { n+=1; }
        for _ in (-2147483648i32..=-2147483646i32).rev() { n+=1; }
        for _ in 2..=1 { n+=100; }
        n
    }"#,
    );
}

#[test]
fn ranges_infer_signed_endpoints_and_support_mutable_loop_bindings() {
    model(
        r#"#[contract] pub fn test()->i32 ensures { result == 5 } {
        let mut n=0i32;
        for mut i in -2..=2 { i+=1; n+=i; }
        for i in (1i32..4).rev() { n+=i; }
        for i in 1i32..4 { n-=i; }
        n
    }"#,
    );
}

#[test]
fn a_callback_capture_is_copied_once_for_the_whole_traversal() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==11 } {
        let mut private=1u32;
        let mut external=0u32;
        (0..3).map(move |x| { private+=1;private })
            .inspect(|v| {external+=*v;}).for_each(|_| {});
        private + external + 1
    }"#,
    );
}

#[test]
fn skipping_and_taking_only_run_the_callbacks_rust_would_call() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==35 } {
        let mut n=0u32;
        let s = (0..6).inspect(|_| { n+=10; }).skip(1).take(2)
          .map(|i| i+1).sum::<u32>();
        n+s
    }"#,
    );
}

#[test]
fn skip_while_calls_end_at_the_first_nonmatching_item() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==39 } {
        let mut n=0u32;
        let s = (0..8).skip_while(|&v| { n+=10; v<2 }).take_while(|v| *v < 5).sum::<u32>();
        n+s
    }"#,
    );
}

#[test]
fn aggregate_identities_and_early_search_results() {
    model(
        r#"#[contract] pub fn test()->bool ensures { result } {
        (0..0).sum::<u32>() == 0 && (0..0).product::<u32>() == 1 &&
        (1..=4).product::<u32>() == 24 && (1..5).next().unwrap()==1 &&
        (1..5).next_back().unwrap()==4 && (1..5).last().unwrap()==4 &&
        (1..5).nth(1usize).unwrap()==2 && (1..5).nth(4).is_none() &&
        (0..0).all(|_| false) && !(0..0).any(|_| true)
    }"#,
    );
}

#[test]
fn missing_values_filter_or_stop_as_requested() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==6 } {
        let a = (0..5).map_while(|i| (i!=2).then_some(i)).sum::<u32>();
        let b = (0..5).filter_map(|i| (i!=2).then_some(i)).nth(3).unwrap();
        let c = (0..4).rev().filter(|&x| x>0).step_by(2).last().unwrap();
        a+b+c
    }"#,
    );
}

#[test]
fn an_adapter_in_a_for_loop_shares_the_same_continue_target() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==6 } {
        let mut sum=0u32;
        for n in (0..10).filter(|&i| i>0).map(|i| i*2) {
            if n==2 {continue;}
            if n>6 {break;}
            sum+=n;
        }
        sum-4
    }"#,
    );
}

#[test]
fn nested_closures_cannot_return_past_the_iterator() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==17 } {
        let offset: isize = 2isize;
        let target: usize = offset as usize;
        (0..4).fold(0u32,|acc,n| { if n==target {return acc+10;} acc+n }) + 3
    }"#,
    );
}

#[test]
fn a_filtered_take_must_bound_inspected_items_instead_of_matches() {
    let s = r#"#[contract] pub fn test()->u32 ensures { result == 9 } {
        (0..10).filter(|x| *x==9).take(1).sum::<u32>()
    }"#;
    model(s);
    assert!(proof_error(&s.replace("== 9", "== 0")).contains("Verification failed"));
}

#[test]
fn type_check_iterator_adapters_and_reducers() {
    for (expr, expected) in [
        ("(true..false).count()", "primitive endpoints"),
        ("v.iter().filter(|_| true).rev().fold(1u32,|x,_|x)", ""),
        ("v.iter().take_while(|_|true).rev().count()", "put rev"),
        ("v.iter().map::<_,_>(|x|x).count()", "infer"),
        ("v.iter().filter().count()", "invalid iterator adapter"),
        ("v.iter().position(|x|x)", "expected Bool"),
        ("v.iter().find(|x|*x)", "expected Bool"),
        ("v.iter().unknown().count()", "unknown method"),
        ("v.iter().filter_map(|x|x).count()", "Option result"),
        ("v.iter().find_map(|x|x)", "Option result"),
        ("v.iter().sum::<u64>()", "numeric type"),
        ("v.iter().sum::<4>()", "result type"),
        ("v.iter().fold(1u32,|a,x| x>0)", "expected U32"),
        ("v.iter().fold(1u32,|x,x|x)", "distinct callback"),
        ("v.iter().fold(1u32,|x|x)", "callback"),
        (
            "v.iter().map(|_|true).product()",
            "invalid iterator terminal",
        ),
        ("v.iter().map(|_|true).max()", ""),
        ("v.iter().map(|x|Some(x)).max()", "invalid operation"),
        (
            "v.iter().map(|x|Some(x)).last().into_val()",
            "local SDK result",
        ),
        ("v.iter().nth(true)", "expected U32"),
        ("v.iter().count(1)", "invalid iterator terminal"),
        ("v.iter().take(false).count()", "expected U32"),
        ("v.iter().skip(1).step_by(2).any(|_| 7u32)", "expected Bool"),
        (
            "v.iter().next().map(|x| true).unwrap_or(8u32)",
            "expected Bool",
        ),
        ("v.iter().inspect(|x|*x).last()", "expected Void"),
        ("v.iter().filter(|x|*x).count()", "expected Bool"),
        ("v.iter().reduce(|_,_|false)", "expected U32"),
        ("v.iter().for_each(|n|n)", "expected Void"),
        ("v.iter().enumerate().map(|x| *x).count()", "unary operator"),
    ] {
        let body = format!("#[contract] pub fn test(v:Vec<u32>){{let _ = {expr};}}");
        if expected.is_empty() {
            rattle_soroban::compile_unverified(&crate::contract(&body)).unwrap();
        } else {
            let error = diagnostic(&body);
            assert!(error.contains(expected), "{expr}: {error}");
        }
    }
}

#[test]
fn zero_step_traps_even_on_an_empty_input() {
    model(
        r#"#[contract] pub fn empty(k:u32)->u32
        traps_if { k==0 }
        ensures { result==0 }
        { (0..0).step_by(k as usize).count() as u32 }"#,
    );
    model(
        r#"#[contract] pub fn stride(k:u32)->u32
        traps_if { k==0 }
        ensures { result<=3 }
        { (0..3).step_by(k as usize).count() as u32 }"#,
    );
}

#[test]
fn try_fold_and_try_for_each_propagate_only_the_first_failure() {
    model(
        r#"#[contracterror] enum Stop { Invalid=9 }
        #[contract] pub fn total()->bool ensures { result } {
            let a:Option<u32>=(0..3).try_fold(0, |sum, i| sum.checked_add(i));
            let b=(0..5).try_rfold(0u32, |sum,n| (n!=1).then_some(sum+n));
            let mut seen=0u32;
            let done:Result<(),Stop>=(0..5).try_for_each(|n| {
                seen+=1;
                if n==2 {return Err(Stop::Invalid);}
                Ok(())
            });
            a.unwrap()==3 && b.is_none() && done.is_err() && seen==3
        }"#,
    );
    let err =
        diagnostic("#[contract] pub fn f(){let _=(0..2).try_fold(0u32,|x,y| Some(missing));}");
    assert!(err.contains("unknown value"), "{err}");
    for expr in [
        "(0..2).try_fold(0u32, |x,y| x+y)",
        "(0..2).try_rfold(0u32, |_,_|Some(true))",
        "(0..2).try_for_each(|n| Some(n))",
    ] {
        let error = diagnostic(&format!("#[contract] pub fn fail(){{let _ = {expr};}}"));
        assert!(error.contains("needs an Option or Result"), "{error}");
    }
}

#[test]
fn option_producing_adapters_typecheck_their_callback_before_traversal() {
    for call in [
        "find_map(|x:u64|Some(x))",
        "filter_map(|x:u64|Some(x)).next()",
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn run(){{let _=(0u32..4).{call};}}"
        ));
        assert!(msg.contains("closure parameter"), "{msg}");
    }
}

#[test]
fn zip_pulls_the_right_only_after_an_item_survives_the_left() {
    model(
        r#"#[contract]pub fn run()->(u32,u32,u32)
        ensures{result.0==15 && result.1==2 && result.2==4}
    {
        let mut left=0u32; let mut right=0u32;
        let sum=(1u32..5).inspect(|_|left+=1)
            .zip((1u32..5).inspect(|_|right+=1).filter(|n|*n%2==0))
            .take(2).fold(0u32,|s,(n,t)|s+n+t*2);
        (sum,left,right)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures {result==3} {
        let mut calls=0u32;
        for _ in (0u32..6).inspect(|_|calls+=1).zip(4294967294u32..=4294967295u32) {}
        calls
    }"#,
    );
}

#[test]
fn chain_finishes_an_inclusive_max_and_then_switches_to_the_second_source() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==34} {
        let first=(4294967295u32..=4294967295u32).chain(3u32..5).skip(1)
           .fold(0u32,|s,n|s*10+n);
        first
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==4321}{
        (1u32..3).chain(3u32..5).rev().fold(0u32,|s,n|s*10+n)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==2367} {
        (2u32..6).take_while(|v|*v!=4).chain((5u32..8).filter(|v|*v>5))
             .fold(0u32,|s,n|s*10+n)
    }"#,
    );
}

#[test]
fn shared_zip_pairs_carry_each_reference_depth() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==18} {
         let xs=[1u32,2];let ys=[3u32,4];
         let a=xs.iter().zip(ys.iter()).map(|(x,&y)|*x*y).sum::<u32>();
         let b=xs.iter().enumerate().fold(0u32,|v,(i,x)|v+i as u32 + *x);
         let c=xs.iter().zip(0u32..2).map(|pair|*pair.0).sum::<u32>();
         a+b+c
    }"#,
    );
    let msg = proof_error(
        r#"#[contract]pub fn run()->u32 ensures{result==1}{
        [1u32,2,3].iter().zip(1u32..4).count() as u32
    }"#,
    );
    assert!(msg.contains("result"), "{msg}");
}

#[test]
fn combination_errors_never_drop_mutability_or_change_the_iteration_order() {
    for (expr, reason) in [
        ("a.iter_mut().zip(b.iter())", "owned or shared"),
        ("b.iter().zip(a.iter_mut())", "map a mutable"),
        ("a.iter().chain(b)", "matching iterator"),
        ("(0u32..2).chain(1i32..3)", "matching iterator"),
        (
            "(0u32..3).filter(|_|true).zip(a).rev()",
            "exact guest length",
        ),
        ("a.iter().zip()", "one iterable"),
        ("b.iter().chain(a.iter_mut())", "map a mutable"),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut a=[2u32,3];let b=[4u32,5]; for _ in {expr}{{}} }}"
        ));
        assert!(err.contains(reason), "{expr}: {err}");
    }
}

#[test]
fn chain_preserves_component_depths_and_the_order_of_borrowed_pairs() {
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==32} {
            let a=[2u32,3];
            let b=[4u32,5];
            a.iter().enumerate().chain(b.iter().enumerate())
             .fold(0u32,|s,(i,v)| s+i as u32 + *v*2 + i as u32)
        }"#,
    );
    let err = diagnostic(
        r#"#[contract]pub fn run(){
        let a=[2u32,3];
        for _ in a.iter().enumerate().chain(a.into_iter().enumerate()){}
    }"#,
    );
    assert!(err.contains("matching iterator"), "{err}");
}

#[test]
fn escaping_tuples_preserve_values_across_a_chain_of_local_copies() {
    model(
        r#"#[contract]pub fn run(n:u32)->(u32,u32)
        ensures { result.0 == n && result.1 == 3 } {
            let mut a=(n,3u32); let b=a; let c=b;
            a=(7u32,9u32);
            c
        }"#,
    );
    model(
        r#"#[contract]pub fn run(n:(u32,u32))->u32
        ensures { result==n.0 } {
            let a=n; let b=a; let c=b;
            c.0
        }"#,
    );
}
