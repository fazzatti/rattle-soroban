//! Rust combinators must preserve side effects, including in discarded
//! eager arguments and early returns from nested callbacks.
use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::compile_unverified;

const CODE: &str = "#[contracterror] enum Failure { Missing=7, Denied=9 }";

#[test]
fn eager_arguments_are_evaluated_once_in_source_order() {
    model(
        r#"#[contract] pub fn eager(flag:bool)->(u32,u32)
        ensures { result.0 == 123 }
        ensures { result.1 == if flag {1u32} else {12u32} }
        {
            let mut n = 0u32;
            let a = flag.then_some({ n = n * 10 + 1; n });
            let v = a.or(Some({ n = n * 10 + 2; n }))
                .map_or({ n = n * 10 + 3; n }, |v| v);
            (n, v)
        }"#,
    );
}

#[test]
fn defaults_do_not_run_on_the_other_path() {
    model(
        r#"#[contract] pub fn lazy(flag:bool)->u32
        ensures { result == if flag {2u32} else {5u32} }
        {
            let mut n = 1u32;
            let _ = flag.then(|| { n += 1; n })
              .or_else(|| { n += 4; Some(n) })
              .unwrap_or_else(|| { n += 16; n });
            n
        }"#,
    );
}

#[test]
fn captured_mutations_survive_a_return_and_skip_later_assignments() {
    let body = r#"#[contract] pub fn attempts(stop:bool)->(u32,u32)
        ensures { result.0 == if stop {3u32} else {9u32} }
        ensures { result.1 == if stop {10u32} else {12u32} }
        {
            let mut total = 0u32;
            let score = Some(3u32).map(|n| {
                total += n;
                if stop { return 10u32; }
                total += 6;
                12u32
            });
            (total, score.unwrap())
        }"#;
    model(body);
    assert!(proof_error(&body.replace("3u32} else", "9u32} else")).contains("Verification failed"));
}

#[test]
fn move_copies_mutable_captures_and_closure_bindings_shadow_locals() {
    model(
        r#"#[contract] pub fn local()->u32
        ensures { result == 13 }
        {
            let v=8u32;
            let mut n=1u32;
            let m=Some(3u32).map(move |v:u32| -> u32 { n += v; n }).unwrap();
            n + m + v
        }"#,
    );
}

#[test]
fn borrowed_patterns_parameters_and_value_callbacks_have_distinct_scopes() {
    model(
        r#"fn twice(x:u32)->u32 { x*2 }
        fn nonzero(x:&u32)->bool { *x > 0 }
        #[contract] pub fn found()->u32 ensures { result == 4 } {
            let x = *&2u32;
            Some(x).filter(nonzero).filter(|&n| n < 4).filter(|n:&u32| *n > 1)
                .map(twice).expect("filtered")
        }"#,
    );
}

#[test]
fn associated_functions_and_typed_callbacks_obey_the_expected_return_type() {
    model(
        r#"#[contract] pub struct C;
        #[contractimpl] impl C {
            fn proposal(n:u32)->u32 { n }
            fn yes(n:u32)->bool { n==1 }
            pub fn accepted()->bool ensures { result } {
                Some(1u32).map(C::proposal).is_some_and(Self::yes)
                  && Some(2u32).is_none_or(|n| -> bool { n==2 })
            }
        }"#,
    );
}

#[test]
fn residuals_return_from_the_callback_only() {
    model(
        r#"#[contract] pub fn increment(n:u32)->u32
        ensures { n != u32::MAX || result == 19 }
        ensures { n != 0 || result == 1 }
        {
            let v = Some(n).and_then(|v| {
                let next = v.checked_add(1)?;
                Some(next)
            });
            v.unwrap_or(19)
        }"#,
    );
}

#[test]
fn converting_results_keeps_the_right_success_and_error_arm() {
    let s = r#"#[contract] pub fn current(flag:bool)->(bool,bool,bool,bool)
        ensures { result.0 == flag && result.1 != flag && result.2 == flag && result.3 != flag }
        {
            let a = flag.then_some(9u32).ok_or_else(|| Failure::Missing);
            let b: Result<u32,Failure> = a.map_err(|_| Failure::Denied);
            (a.ok().is_some(), a.err().is_some(), b.is_ok_and(|x| x==9), b.is_err_and(|_| true))
        }"#;
    model(&format!("{CODE} {s}"));
}

#[test]
fn results_can_transform_the_error_or_supply_a_replacement() {
    let s = r#"#[contract] pub fn test()->u32 ensures { result == 20 }
        {
            let a = false.then_some(1u32).ok_or(Failure::Missing);
            let b:Result<u32,Failure> = a.or(Ok(12));
            let q:Result<u32,Failure> = b.and(Ok(8));
            let _:Failure = a.expect_err("must be missing");
            b.expect("replacement") + q.unwrap_or_else(|_| 99)
        }"#;
    model(&format!("{CODE} {s}"));
}

#[test]
fn both_branches_of_inspect_preserve_the_original_choice() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==6 } {
        let mut seen = 0u32;
        let v = Some(3u32).inspect(|n| { seen = *n; }).unwrap();
        v + seen
    }"#,
    );
}

#[test]
fn callback_diagnostics_reject_invalid_substitutions_and_signatures() {
    for (expr, expected) in [
        ("u32::missing()", "unknown function"),
        ("U256::missing()", "unknown function"),
        ("u32::checked_add(false,1)", "expected U32"),
        ("v.map(missing)", "local callback"),
        ("v.map(read_env)", "local callback"),
        ("v.map(zero)", "argument"),
        ("v.map(wrong)", "expected Bool"),
        ("v.map(|x,y| x)", "callback"),
        ("v.map(async |n| n)", "synchronous closure"),
        ("v.map(|n:bool| n)", "closure parameter"),
        ("v.map(|n:&u32| *n)", "closure parameter"),
        ("v.filter(|n:u32| n>0)", "closure parameter"),
        ("v.map(|&n| n)", "shared callback reference"),
        ("v.map(|ref n| n)", "distinct callback"),
        ("v.map(|result| result)", "reserved local"),
        ("v.map(|n| -> Missing { n })", "unknown Soroban type"),
        ("v.inspect(|n| *n)", "expected Void"),
        ("v.map(|_| ()).into_val()", "local SDK result"),
        ("v.map(|x| Some(x)).into_val()", "local SDK result"),
        ("v.expect(1)", "literal message"),
        ("v.expect_err(\"oops\")", "invalid expect_err"),
        ("v.and_then(|n| n)", "must preserve"),
        ("v.or_else(|| Some(true))", "preserve the success"),
        ("v.zip(true)", "another Option"),
        ("v.unzip()", "optional pair"),
        ("Some((1u32,true,2u32)).unzip()", "unzip"),
        ("v.ok_or_else(|| 1u32).into_val()", "local SDK result"),
        (
            "v.ok_or(Failure::Denied).map_err(|_| 3u32).into_val()",
            "local SDK result",
        ),
        (
            "v.ok_or(Failure::Denied).filter(|_| true)",
            "invalid filter",
        ),
        ("true.then(|| ()).into_val()", "local SDK result"),
        ("true.then_some(()).into_val()", "local SDK result"),
    ] {
        let body = format!("{CODE} fn zero()->u32{{0}} fn wrong(n:bool)->bool{{n}} fn read_env(e:Env,n:u32)->u32{{n}} #[contract] pub fn f(v:Option<u32>){{ let _ = {expr}; }}");
        let err = compile_unverified(&contract(&body))
            .err()
            .unwrap_or_else(|| panic!("accepted {expr}"));
        assert!(err.contains(expected), "{expr}: {err}");
    }
}

#[test]
fn callback_cannot_inject_an_error_of_another_type() {
    let err = diagnostic(&format!(
        "{CODE} #[contracterror] enum Older {{ Empty=9 }}
        #[contract] pub fn f(a: Result<u32, Failure>, b: Result<u32, Older>) {{
           let _ = a.and(b);
        }}"
    ));
    assert!(err.contains("preserve"), "{err}");
}

#[test]
fn ordinary_callback_names_remain_visible_alongside_templates() {
    model(
        r#"fn id<T>(x:T)->T{x}
    fn plain(n:u32)->u32{n}
    #[contract] pub fn test(x:u32)->u32 ensures {result==x} { Some(id(x)).map(plain).unwrap() }"#,
    );
    assert!(diagnostic("#[contract]pub fn test(x:bool){x.then_some();}").contains("then_some"));
}
