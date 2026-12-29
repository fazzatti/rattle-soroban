use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{compile, compile_unverified};

#[test]
fn early_returns_keep_each_tuple_field_under_its_own_guard() {
    let source = r#"#[contract] pub fn classify(word:u32, state:u32)->(u32,u32)
        ensures { result.1 <= 2 }
        ensures { state != 0 || result.1 == 1 }
        ensures { state != 1 || result.1 == 2 }
        ensures { result.1 != 0 || result.0 == word }
        ensures { result.1 == 0 || result.0 == 0 }
    {
        if state == 0 { return (0, 1); }
        if state == 1 { return (0, 2); }
        (word, 0)
    }"#;
    model(source);
    for (from, to) in [
        ("(0, 1)", "(0, 2)"),
        ("(0, 2)", "(word, 2)"),
        ("(word, 0)", "(0, 0)"),
    ] {
        let diagnostic = proof_error(&source.replace(from, to));
        assert!(diagnostic.contains("classify") && !diagnostic.contains("timeout"));
    }
}

#[test]
fn continue_advances_the_index_and_break_skips_subsequent_iterations() {
    let s = r#"#[contract] pub fn total(end:u32)->u32
        requires { end <= 4 }
        ensures { result == if end <= 2 { 0u32 } else { 2u32 } }
        {
            let mut n=0u32;
            for i in 0..4 {
                if i==end { break; }
                if i<2 { continue; }
                n+=i;
                if n==2 { break; }
            }
            n
        }"#;
    model(s);
    assert!(
        proof_error(&s.replace("else { 2u32 }", "else { 5u32 }")).contains("Verification failed")
    );
}

#[test]
fn labelled_outer_breaks_and_continues_preserve_each_exited_scope() {
    model(
        r#"#[contract] pub fn grid()->u32 ensures { result==12 } {
        let mut n=0u32;
        'row: for i in 0..4 {
            for j in 0..3 {
                if i==1 { continue 'row; }
                if i==2 && j==1 { break 'row; }
                n+=3;
            }
        }
        n
    }"#,
    );
}

#[test]
fn a_loop_break_produces_the_result_expression() {
    model(
        r#"#[contract] pub fn count(b:bool)->u32
        ensures { result == if b { 3u32 } else { 8u32 } }
        {
            let mut n=0u32;
            let found = #[bounded(3)] loop {
                if b { break 3u32; }
                n+=1;
                if n==2 { break 8u32; }
            };
            found
        }"#,
    );
}

#[test]
fn a_callback_can_return_from_inside_a_bounded_loop() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result == 8 } {
        let mut n=0u32;
        let v=Some(4u32).map(|x| {
            for i in 0..3 {
                n+=1;
                if i==1 { return x + n; }
            }
            0u32
        });
        n + v.unwrap()
    }"#,
    );
}

#[test]
fn closure_and_loop_exits_do_not_bypass_the_function_epilogue() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==4 } {
        let mut n=0u32;
        #[bounded(4)] while n<4 {
            n+=1;
            if n==1 { continue; }
            if n==2 { break; }
        }
        let v = Some(n).map(|n| { return n; });
        n + v.unwrap()
    }"#,
    );
}

#[test]
fn dynamic_nonlocal_exits_lift_back_to_the_original_labels() {
    let source = contract(
        r#"#[contract] pub fn scan(n:u32)->u32 reads {} {
        let mut out=0u32;
        'again: loop {
            for i in 0..n {
                if i==0 { continue; }
                out=i;
                break 'again;
            }
            break;
        }
        out
    }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
    assert!(compile(&source, true)
        .err()
        .unwrap()
        .contains("finite loop"));
}

#[test]
fn labels_are_local_to_the_closure_and_break_values_must_agree() {
    for (code, why) in [
        ("break;", "matching enclosing loop"),
        ("continue;", "matching enclosing loop"),
        ("loop {break 'missing;}", "matching enclosing loop"),
        ("while true { break 1u32; }", "expected Void"),
        (
            "let _ = loop { if true { break 1u32; } break false; };",
            "expected U32",
        ),
        (
            "loop { let _=Some(1u32).map(|_| {break;}); }",
            "matching enclosing loop",
        ),
        (
            "loop { let _=Some(1u32).map(|_| {continue;}); }",
            "matching enclosing loop",
        ),
        (
            "let _ = Some(1u32).map(|x| { if x==0 { return false; } x });",
            "expected Bool",
        ),
    ] {
        let err = diagnostic(&format!("#[contract] pub fn test(){{ {code} }}"));
        assert!(err.contains(why), "{code}: {err}");
    }
}

#[test]
fn compound_assignments_capture_the_local_after_the_entire_rhs() {
    model(
        r#"#[contract] pub fn test()->u32 ensures { result==11 } {
        let mut n=3u32;
        n+=Some(4u32).map(|x| { n=7; return x; }).unwrap();
        n
    }"#,
    );
}

#[test]
fn a_view_must_stay_pure_inside_an_early_returning_callback() {
    let e = diagnostic(
        r#"#[view] fn compute(n:u32)->u32 {
            Some(n).map(|x| { if x==0 {return 0;} assert!(x>0); x }).unwrap()
        }
        #[contract] pub fn run(n:u32)->u32 {compute(n)}"#,
    );
    assert!(e.contains("can only read"), "{e}");
}

#[test]
fn univariate_decisions_split_the_full_domain_at_each_boundary() {
    let s = r#"#[contract] pub fn smaller(n:u32)->u32
        ensures { result == if n < 3 { n } else { 3 } }
        {
            let mut i=0u32;
            #[bounded(4)] loop { if i==n || i==3 { break i; } i+=1; }
        }"#;
    let source = model(s);
    assert!(source.contains("requires { v0 ≡ 1 }"), "{source}");
    assert!(source.contains("requires { v0 ≡ 2 }"), "{source}");
    assert!(proof_error(&s.replace("n < 3", "n < 2")).contains("Verification failed"));
}

#[test]
fn many_correlated_branches_use_the_general_wasm_check() {
    let mut expr = String::from("n");
    for i in 0..10 {
        expr = format!("if n=={i} {{ {i} }} else {{ {expr} }}");
    }
    model(&format!(
        "#[contract] pub fn cases(n:u32)->u32 ensures {{ result==n }} {{ {expr} }}"
    ));
}

#[test]
fn a_while_loop_must_reject_invalid_limits_too() {
    assert!(
        diagnostic("#[contract]pub fn run(){#[bounded(65)] while false {}}")
            .contains("cannot exceed 64")
    );
}

#[test]
fn an_oversized_while_body_cannot_bypass_the_unrolling_budget() {
    let body = "let n=1;".repeat(150);
    let msg = diagnostic(&format!(
        "#[contract]pub fn run(){{#[bounded(64)]while false{{{body}}}}}"
    ));
    assert!(msg.contains("too many instructions"), "{msg}");
}
