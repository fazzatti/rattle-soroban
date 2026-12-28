use crate::{diagnostic, model, proof_error};

#[test]
fn integer_interval_coverage_includes_the_extreme_values() {
    let signed = r#"#[contract]pub fn sign(n:i128)->i32
        ensures { result == if n<0 {-1i32} else if n==0 {0i32} else {1i32} }
    { match n { ..0 => -1i32, 0 => 0i32, 1.. => 1i32 } }"#;
    model(signed);
    model(
        r#"#[contract]pub fn run(n:u128)->u128 ensures {result==n} {
       match n {u128::MAX=>u128::MAX, x @ 0..u128::MAX =>x}
    }"#,
    );
    model(
        r#"const B:u32=3;
        #[contract]pub fn run(x:u32)->bool ensures {result==(x<=3)} {
            match x {0..=2 | B => true, 4.. => false}
        }"#,
    );
    let msg = diagnostic(&signed.replace("1.. =>", "2.. =>"));
    assert!(msg.contains("non-exhaustive"), "{msg}");
    let msg = proof_error(&signed.replace("1.. => 1i32", "1.. => 2i32"));
    assert!(msg.contains("Verification failed"), "{msg}");
}

#[test]
fn guards_run_only_for_matching_alternatives_and_retry_in_order() {
    model(
        r#"#[contract] pub fn run(n:u32)->u32
        ensures {result==if n==1 {21} else if n<3 {10} else {0}} {
        let mut attempts=0u32;
        let r=match n {
            x @ 0..=1 | x @ 1..=2 if { attempts+=1;attempts==2 } => x,
            _=>0u32,
        };
        attempts * 10 + r
    }"#,
    );
    model(
        r#"#[contract]pub fn pick(n:u32)->u32 ensures {result==n} {
        let x=match Some(n) {
            Some(0 | 1) if n==0 => return 0u32,
            Some(x @ (0..=3 | 4..)) =>x,
            None=>9u32,
        };
        x
    }"#,
    );
    model(
        r#"#[contract]pub fn test(n:u32)->bool ensures {result==(n<6 && n!=3)} {
        matches!(Some(n),Some(x @ (0..=2|4..)) if x<6,)
    }"#,
    );
}

#[test]
fn single_evaluation_and_bindings_survive_if_and_while_let_chains() {
    model(
        r#"#[contract]pub fn run(flag:bool)->u32
        ensures {result==if flag {12} else {43}} {
        let x=42u32;
        let mut hits=0u32;
        let y=if let Some(x)={hits+=1;flag.then_some(5u32)}
            && x>2 && let Some(v)={hits+=1;x.checked_mul(2)} { v }else{x};
        y+hits
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures {result==7} {
        let x=1u32;
        let mut cursor=Some(3u32);
        let mut n=0u32;
        #[bounded(3)]
        while let Some(x)=cursor && x>0 {n+=x;cursor=x.checked_sub(1);}
        x+n
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures {result==3}{
        let mut n=0u32;
        for x in 0..6 {
            let Some(y)=x.checked_sub(1) else {continue;};
            let Some(v)=(y<3).then_some(y) else {break;};
            n+=v;
        }
        n
    }"#,
    );
}

#[test]
fn product_patterns_only_inspect_a_selected_payload() {
    model(
        r#"#[contracttype] struct Quote{units:u32, cost:u32}
        #[contracttype] struct Pair(u32,u32);
        #[contract]pub fn check(n:u32)->bool ensures {result==(n==3)}{
            let quote=Quote{units:n,cost:5};
            let pair=Pair(n,7u32);
            matches!(quote,Quote{cost:5,units:3}) &&
            matches!(quote,Quote{units,..} if units==3) &&
            matches!(pair,Pair(3,b) if b==7) &&
            matches!((0u32,n,7u32),(0,..,7)) &&
            matches!([1u32,n,7],[..,3,7])
        }"#,
    );
    model(
        r#"#[contract]pub fn pick(x:u32,y:u32)->u32 ensures {result==x} {
      match (x,y) { (n,0) | (n,1) => n, (n,_) => n }
    }"#,
    );
}

#[test]
fn malformed_and_incomplete_patterns_leave_no_executable() {
    for (code, msg) in [
        ("match n {1..1=>2,_=>1}", "empty range"),
        ("match n {..0=>2,_=>1}", "empty range"),
        ("match n {n.. =>2,_=>1}", "literal integers"),
        ("match true {0..=1=>2,_=>1}", "range patterns"),
        ("match n {Some(x)=>x,_=>1}", "pattern does not match"),
        ("match Some(n){Some(x)|None=>1,_=>2}", "same names"),
        ("match (n,true){(x,_)|(_,x)=>1,_=>2}", "different binding"),
        ("match true {true if true=>1,false=>2}", "non-exhaustive"),
        ("match n { _ if true=>1 }", "non-exhaustive"),
        ("match (n,n){(_,..,_,..)=>1}", "invalid rest"),
        ("match [n]{[x,y,..]=>1}", "invalid rest"),
        ("match n {[x]=>1}", "variant binding"),
        ("match n {ref v=>1}", "pattern binding"),
        ("match n { 0..3=>1, 0..3=>2, _=>3 }", "duplicate match"),
        ("match n { 0..3 if false=>1, 3.. =>2 }", "non-exhaustive"),
    ] {
        let err = diagnostic(&format!("#[contract] pub fn bad(n:u32)->u32{{{code}}}"));
        assert!(err.contains(msg), "{code} {err}");
    }
    for (decl, pattern, msg) in [
        ("struct A{x:u32}", "A{x,x}", "duplicate field"),
        ("struct A{x:u32,y:u32}", "A{x}", "record pattern"),
        ("struct A{x:u32}", "A(x)", "tuple record"),
        ("struct A(u32);", "A{x}", "named record"),
    ] {
        let err = diagnostic(&format!(
            "#[contracttype] {decl} #[contract]pub fn bad(a:A)->u32{{match a{{{pattern}=>1}}}}"
        ));
        assert!(err.contains(msg), "{err}");
    }
    model("const B:bool=true; #[contract]pub fn run(x:bool)->bool ensures{result==x} {match x {B=>true, false=>false}}");
}

#[test]
fn nested_alternatives_and_guard_code_have_separate_budgets() {
    let choices = |n: u32| (0..n).map(|x| x.to_string()).collect::<Vec<_>>().join("|");
    let a = choices(9);
    let err = diagnostic(&format!(
        "#[contract] pub fn bad(n:u32)->bool{{matches!((n,n),({a},{a}))}}"
    ));
    assert!(err.contains("64 alternatives"), "{err}");
    let cond = "let k=0;".repeat(140);
    let p = choices(64);
    let err = diagnostic(&format!(
        "#[contract]pub fn bad(n:u32)->bool{{matches!(n,{p} if {{{cond} true}})}}"
    ));
    assert!(err.contains("guard expands"), "{err}");
}

#[test]
fn a_symbol_constant_needs_a_fallback() {
    model(
        r#"const PICK:Symbol="pick";
       #[contract]pub fn run(x:Symbol)->bool ensures {result==(x==PICK)} {
           matches!(x,PICK)
       }"#,
    );
}
