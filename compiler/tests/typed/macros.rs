use crate::{diagnostic, model, proof_error};

#[test]
fn a_macro_preserves_expression_precedence_and_evaluates_each_use() {
    model(
        r#"
        macro_rules! twice { ($v:expr) => { $v * 2 } }
        macro_rules! plus_one { ($v:expr) => { $v + 1 } }
        #[contract] pub fn run()->bool ensures{result}{
            let mut n=0u32;
            let out=twice!({n+=1; n});
            out==2 && n==1 && twice!(3u32+1)==8 && plus_one!(1u32)*5==10
        }
    "#,
    );
    assert!(proof_error(
        r#"
        macro_rules! twice { ($v:expr) => { $v * 2 } }
        #[contract] pub fn run()->u32 ensures{result==4}{twice!(1u32+2)}
    "#
    )
    .contains("run"));
}

#[test]
fn unmatched_input_names_the_invocation() {
    let e = diagnostic(
        r#"macro_rules! ty{ ($name:ident)=>{1u32} }
        #[contract] pub fn run()->u32{ty!(1+1)}"#,
    );
    assert!(e.contains("no rule matched") && e.contains("ty!"), "{e}");
}

#[test]
fn lexical_definitions_shadow_only_inside_their_scope() {
    model(
        r#"
        macro_rules! price { ($v:expr)=>{ $v + 10 } }
        mod rates {
            pub fn early(v:u32)->u32{price!(v)}
            macro_rules! price { ($v:expr)=>{ $v + 20 } }
            pub fn late(v:u32)->u32{price!(v)}
        }
        #[contract] pub fn run()->bool ensures{result}{
            let outer=price!(1u32);
            let local={
                macro_rules! price [ ($v:expr)=>{ $v * 4 }; ];
                price!(5u32)
            };
            let end=price!(2u32);
            outer==11 && local==20 && end==12 &&
                rates::early(1)==11 && rates::late(1)==21
        }
    "#,
    );
    model(
        r#"
        macro_rules! wrap { ($v:expr)=>{{ let n=9u32; n + $v }} }
        #[contract] pub fn run()->bool ensures{result}{
            let n=3u32;
            macro_rules! caller { ()=>{ n } }
            let n=4u32;
            wrap!(n)==13 && caller!()==3 && n==4 && wrap!(wrap!(n))==22
        }
    "#,
    );
    let bad = diagnostic(
        r#"
        macro_rules! capture { ()=>{ n } }
        #[contract]pub fn run(n:u32)->u32{capture!()}
    "#,
    );
    assert!(bad.contains("cannot capture"), "{bad}");
}

#[test]
fn helper_items_repetitions_and_forwarded_fragments_keep_their_shape() {
    model(
        r#"
        /// Local schedules share one declaration.
        macro_rules! plans {
            ($($vis:vis fn $name:ident($var:ident:$ty:ty) = $term:expr;)+) => {
                $($vis fn $name($var:$ty)->$ty { $term })+
            }
        }
        plans!{
            fn base(x:u32) = x+2;
            fn twice(x:u32) = x+x;
        }
        macro_rules! total { ($($e:expr),*$(,)?)=>{0u32 $(+ $e)*} }
        macro_rules! groups { ($([$($x:expr),*]),+)=>{ total!($(total!($($x),*)),+) } }
        macro_rules! calculate { ($path:path,$x:literal)=>{ $path($x) } }
        macro_rules! forward { ($x:expr)=>{ calculate!($crate::base,1)+$x } }
        #[contract] pub fn run()->bool ensures{result}{
            let a=groups!([1u32,2u32],[],[4u32,8u32,16u32]);
            let b=total!();
            a==31 && b==0 && total!(2u32,3u32,)==5 && forward!(twice(7))==17
        }
    "#,
    );
    model(
        r#"
        macro_rules! match_one {
            (1u32)=>{1u32};
            ($e:expr)=>{2u32};
        }
        macro_rules! opaque { ($e:expr)=>{match_one!($e)} }
        macro_rules! list {
            ([$n:literal] $($op:tt $x:literal)*)=>{$n $($op $x)*};
            ($($x:literal)=>+)=>{0u32 $(+ $x)+};
            ($x:ident $(,$add:expr)?)=>{$x $(+$add)?};
        }
        #[contract] pub fn run()->bool ensures{result}{
            let n=7u32;
            match_one!(1u32)==1 && opaque!(1u32)==2 && list!([1u32]+2*3)==7 &&
            list!(2=>4=>8)==14 && list!(n)==7 && list!(n,2)==9
        }
    "#,
    );
}

#[test]
fn generated_locals_and_arms_preserve_capture_context_and_lexical_control() {
    model(
        r#"
        macro_rules! positive {
            ($x:expr,$y:expr) => {{
                let mut v=0u32;
                for n in 0u32..3 {
                    if let Some(y)=$x { v+=n+y; }
                }
                v+$y
            }}
        }
        macro_rules! picked {
            ($v:expr, $fallback:expr)=>{match $v {
                Some(n) if n>1=>n+$fallback,
                _=>0u32,
            }}
        }
        macro_rules! using { ($v:expr,$part:expr)=>{$v.map(|n|n+$part)} }
        #[contract]pub fn run()->bool ensures{result}{
            let n=3u32;
            let y=4u32;
            let v=5u32;
            let t=Some(3u32);
            positive!(Some(n),v)==17 && y==4 && picked!(t,n)==6 && using!(Some(10u32),n)==Some(13u32)
        }
    "#,
    );
    model(
        r#"
        macro_rules! skip { ($label:lifetime)=>{continue $label} }
        macro_rules! choose {
            ($outer:lifetime,$n:expr)=>{{
                #[bounded(1)] 'edge: loop {
                    if $n==2 { break $outer; }
                    break 'edge;
                }
            }}
        }
        #[contract]pub fn run()->u32 ensures{result==2}{
            let mut seen=0u32;
            'edge: for n in 0u32..4 {
                seen+=1;
                if n==0 {skip!('edge);}
                choose!('edge,n);
            }
            seen-1
        }
    "#,
    );
}

#[test]
fn captured_arguments_carry_their_caller_provided_binding_names() {
    model(
        r#"
        macro_rules! bind {
            ($var:ident=$value:expr)=>{ let $var=$value; };
        }
        macro_rules! multiply {
            ($name:ident,$times:expr)=>{ $name *= $times; }
        }
        #[contract] pub fn run()->u32 ensures{result==12}{
            bind!(input=3u32);
            let mut x=2u32;
            multiply!(x,input+3);
            x
        }
    "#,
    );
}

#[test]
fn definition_errors_include_invalid_variables_fragments_and_repetitions() {
    for (definition, message) in [
        ("macro_rules! bad {}", "at least one rule"),
        ("macro_rules! bad [()=>{}]", "terminate macro_rules!"),
        (
            "#[macro_export] macro_rules! bad {()=>{}}",
            "without export",
        ),
        (
            "macro_rules! bad {($x:ident $x:tt)=>{}}",
            "duplicate or reserved",
        ),
        (
            "macro_rules! bad {($crate:ident)=>{}}",
            "duplicate or reserved",
        ),
        (
            "macro_rules! bad {($x:value)=>{}}",
            "unknown macro fragment value",
        ),
        (
            "macro_rules! bad {($x:expr + $a:expr)=>{}}",
            "follow an expression",
        ),
        (
            "macro_rules! bad {()=>{$missing}}",
            "unknown macro variable $missing",
        ),
        (
            "macro_rules! bad {($[$x:tt]*)=>{}}",
            "group repeated macro tokens",
        ),
        ("macro_rules! bad {($($x:vis)*)=>{}}", "must consume input"),
        ("macro_rules! bad {($($x:tt))=>{}}", "expected *, + or ?"),
        ("macro_rules! bad {($($x:tt),)=>{}}", "expected *, + or ?"),
        ("macro_rules! bad {($($x:tt),?)=>{}}", "optional repetition"),
        (
            "macro_rules! bad {()=>{macro_rules! child {()=>{1}}}} bad!();",
            "directly in the source",
        ),
    ] {
        let e = diagnostic(&format!("{definition} #[contract] pub fn run()->u32{{0}}"));
        assert!(
            e.contains(message),
            "{definition} expected {message} in {e}"
        );
    }
}

#[test]
fn invalid_invocations_and_mismatched_dimensions_fail_closed() {
    for (rule, call, message) in [
        ("($($x:literal),+)=>{1}", "", "no rule matched"),
        ("($x:ident)=>{1}", "_", "no rule matched"),
        ("($x:expr_2021)=>{1}", "const { 1 }", "no rule matched"),
        ("([$x:tt])=>{1}", "(1)", "no rule matched"),
        ("($($x:ident),*)=>{$x}", "a,b", "still repeating"),
        (
            "($($x:literal),*)=>{$($x)+}",
            "",
            "incompatible with its operator",
        ),
        (
            "($($x:literal),*)=>{$($x)?}",
            "1,2",
            "incompatible with its operator",
        ),
        (
            "($x:ident)=>{$($x)*}",
            "a",
            "requires a variable at this depth",
        ),
        (
            "($($x:ident),*;$($y:literal),*)=>{$($x+$y)*}",
            "a,b;1",
            "different lengths",
        ),
    ] {
        let e = diagnostic(&format!(
            "macro_rules! bad {{ {rule} }} #[contract] pub fn run()->u32{{bad!({call})}}"
        ));
        assert!(
            e.contains(message),
            "{rule}, {call} expected {message} in {e}"
        );
    }
}

#[test]
fn expansion_is_bounded_before_emitting_code() {
    let cases = [
        (
            "macro_rules! again {()=>{again!()}} again!();".to_owned(),
            "recursion",
        ),
        (
            format!(
                "macro_rules! empty {{()=>{{}}}} {}",
                "empty!();".repeat(257)
            ),
            "too many local",
        ),
        (
            format!(
                "macro_rules! deep {{()=>{{{}1{}}}}}",
                "(".repeat(49),
                ")".repeat(49)
            ),
            "too deeply nested",
        ),
        (
            format!("macro_rules! huge {{()=>{{ {} }}}}", "+ ".repeat(262_145)),
            "source with macros exceeds",
        ),
        (
            format!(
                "macro_rules! grow {{ ($x:tt)=>{{ {} }} }} grow!([{}]);",
                "$x ".repeat(260),
                "0 ".repeat(256)
            ),
            "expansion exceeds",
        ),
        (
            format!(
                "macro_rules! miss {{ {} }} miss!({});",
                "(x)=>{};".repeat(1025),
                "y ".repeat(1024)
            ),
            "matching exceeds",
        ),
    ];
    for (src, message) in cases {
        let e = diagnostic(&src);
        assert!(e.contains(message), "expected {message} in {e}");
    }
}

#[test]
fn typed_fragments_can_declare_items_patterns_and_statements() {
    model(
        r#"
        #[allow(unused_macros)]
        macro_rules! make { ($a:meta;$item:item)=>{ #[$a] $item } }
        make!(contracttype;struct Price { cost: u32 });
        macro_rules! fresh { ($x:expr_2021)=>{{
            let cost=$x;
            let p=Price{cost};
            let Price{cost}=p;
            assert_eq!(cost,$x);
            cost
        }} }
        macro_rules! select {
            ($p:pat,$x:expr,$ok:block,$fallback:block)=>{if let $p=$x $ok else $fallback}
        }
        macro_rules! init { ($p:pat_param=$x:expr)=>{let $p=$x;} }
        macro_rules! then { ($s:stmt;$value:expr)=>{{ $s; $value }} }
        macro_rules! ignore { ($s:stmt)=>{true} }
        macro_rules! add { ($name:ident,$v:expr)=>{let $name=$v+1;} }
        #[contract]pub fn run()->bool ensures{result}{
            init!(cost=9u32);
            add!(r#type,4u32);
            let __rm=2u32;
            let a=select!(0|1,1u32,{4u32},{3u32});
            let b=then!(let x:u32=2;x+1);
            let mut n=1u32;
            let c=then!(n+=4;n);
            let d=ignore!(fn f(){});
            let e=ignore!(let Some(v)=None else {return false});
            a==4 && b==3 && c==5 && d && e && fresh!(cost+__rm)==11 && r#type==5
        }
    "#,
    );
}

#[test]
fn a_generated_method_can_carry_inline_verification_clauses() {
    model(
        r#"
        macro_rules! nonnegative { ($x:expr)=>{ $x>=5u32 } }
        macro_rules! contract {
            ($name:ident)=> {
                #[contract] pub fn $name(amount:u32)->u32
                    requires { nonnegative!(amount) }
                    ensures { result == amount-5 }
                { let fee=5u32; amount-fee }
            }
        }
        contract!(net);
    "#,
    );
}

#[test]
fn tokens_match_whole_operators_including_lifetimes() {
    let tokens = [
        "...", "..=", "<<=", ">>=", "::", "=>", "->", "==", "!=", "<=", ">=", "<<", ">>", "..",
        "&&", "||", "+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "'a",
    ];
    let tests = tokens
        .iter()
        .map(|t| format!("one!({t})"))
        .collect::<Vec<_>>()
        .join(" && ");
    model(&format!("macro_rules! one {{($x:tt)=>{{true}}}} #[contract]pub fn run()->bool ensures{{result}}{{{tests}}}"));
}

#[test]
fn nested_sdk_and_rust_macros_receive_resolved_locals_and_patterns() {
    model(
        r#"
        extern crate alloc;
        macro_rules! one { ($x:expr)=>{{
            let n=$x;
            let values=alloc::vec![n;2];
            let choice=match (n,0u32){
                (n,0)|(n,1)=>n,
                _=>1u32,
            };
            let done=#[bounded(1)] loop {break choice;};
            matches!(Some(n), Some(n) if n==done) &&
            matches!(choice,1..=4) && values[0]==n
        }} }
        macro_rules! raw { ($x:expr)=>{{ let r#type=$x; r#type }} }
        #[contract]pub fn run()->bool ensures{result}{
            let __rm0_local1=3u32;
            let n=__rm0_local1;
            one!(n) && raw!(n)==3
        }
    "#,
    );
}

#[test]
fn sdk_declarations_remain_foreign_and_unqualified_macros_use_lexical_scope() {
    model(
        r#"
        macro_rules! sol { ()=>{true} }
        alloy_sol_types::sol! { struct Rate { uint256 amount; } }
        #[contract]pub fn run()->bool ensures{result}{
            sol!() && Rate::abi_decode(&[0u8;32]).is_ok()
        }
    "#,
    );
    for fragment in [
        "before!() } macro_rules! before {()=>{1}}",
        "{macro_rules! before {()=>{1}}} before!() }",
    ] {
        let err = diagnostic(&format!(
            "macro_rules! never {{()=>{{0}}}} #[contract]pub fn run()->u32{{ {fragment}"
        ));
        assert!(err.contains("unknown macro"), "{err}");
    }
}

#[test]
fn forwarded_expressions_remain_opaque_even_to_literal_or_path_matchers() {
    model(
        r#"
        macro_rules! which {
            ($x:literal)=>{1u32};
            ($x:ident)=>{2u32};
            ($x:expr)=>{3u32};
        }
        macro_rules! check { ($x:expr)=>{which!($x)} }
        #[contract]pub fn run()->bool ensures{result}{
            which!(9)==1 && which!(n)==2 && check!(9)==3 && check!(n)==3
        }
    "#,
    );
    let e = diagnostic(
        r#"
        macro_rules! path { ($p:path)=>{1u32} }
        macro_rules! wrap { ($x:expr)=>{path!(scope::$x)} }
        #[contract]pub fn run()->u32{wrap!(name+1)}
    "#,
    );
    assert!(e.contains("no rule matched"), "{e}");
}

#[test]
fn repeated_expressions_require_valid_boundaries_and_braced_statements_are_complete() {
    for (pattern, message) in [
        ("$($x:expr)*", "separate repeated expressions"),
        ("$a:pat | $b:pat", "invalid token after a pattern"),
        ("$f:path($args:expr)", "invalid token after a type or path"),
    ] {
        let e = diagnostic(&format!("macro_rules! m {{({pattern})=>{{0}}}}"));
        assert!(e.contains(message), "{pattern} produced {e}");
    }
    model(
        r#"
        macro_rules! add {
            ($n:ident,$base:expr $(,$other:expr)*) => { $n += $base $(+ $other)* }
        }
        #[contract]pub fn run()->u32 ensures{result==10}{
            let mut n=0u32;
            add!{n,3u32,4u32}
            add!{n,3u32}
            n
        }
    "#,
    );
}

#[test]
fn generated_parameters_and_source_arguments_must_share_a_binding_context() {
    let bad = diagnostic(
        r#"
        macro_rules! run { ($body:expr)=>{#[contract]pub fn run(amount:u32)->u32{$body}} }
        run!(amount);
    "#,
    );
    assert!(bad.contains("cannot capture amount"), "{bad}");
    model(
        r#"
        macro_rules! run {
            ($name:ident,$body:expr)=>{#[contract]pub fn run($name:u32)->u32
                ensures{result==$name} {$body}}
        }
        run!(amount,amount);
    "#,
    );
    model(
        r#"
        macro_rules! sum {
            (tail $(=> $e:expr)*)=>{0u32 $(+$e)*};
            ($($e:expr)=>+)=>{0u32 $(+$e)+};
        }
        #[contract]pub fn run()->u32 ensures{result==6}{sum!(1=>2)+sum!(tail=>3)}
    "#,
    );
}

#[test]
fn sdk_wildcards_unit_patterns_and_mixed_struct_fields_preserve_their_names() {
    model(
        r#"
        use soroban_sdk::{contract,contractimpl,contracttype,Env};
        #[contracttype] struct Quote { amount:u32, add:u32 }
        macro_rules! fee {
            ($v:expr)=>{match Some($v){None=>0u32, Some(v)=>v}}
        }
        macro_rules! skipped { ($s:stmt)=>{1u32} }
        #[contract]pub struct Price;
        #[contractimpl]impl Price{
            pub fn quote(_:Env)->bool ensures{result}{
                let amount=3u32;
                let q=Quote{amount,add:fee!(4u32)};
                let Quote{amount:charge,add}=q;
                add==4 && charge==3 && skipped!(let x:u32)==1
            }
        }
    "#,
    );
}

#[test]
fn invalid_headers_and_builtin_arguments_reach_normal_diagnostics() {
    let nested = diagnostic("macro_rules! invalid { ($($( $x:tt )*)*)=>{} }");
    assert!(nested.contains("must consume input"), "{nested}");
    for body in [
        "fn broken();",
        "fn ;",
        "#[contract]pub fn run()->u32 requires(true) {1}",
        "#[contract]pub fn run()->bool{m!(matches!(1u32))}",
        "#[contract]pub fn run()->bool{m!(alloc::vec![1u32;])}",
    ] {
        let e = diagnostic(&format!(
            "macro_rules! m {{($e:expr)=>{{{{let a=$e;a}}}}}} {body}"
        ));
        assert!(
            !e.contains("no rule matched"),
            "{body} failed inside the matcher: {e}"
        );
    }
}

#[test]
fn macro_expansion_keeps_unlabelled_continues_and_uninitialized_let_diagnostics() {
    model(
        r#"
        macro_rules! skip_even { ($v:expr) => { if $v % 2 == 0 { continue; } } }
        #[contract] pub fn run()->u32 ensures{result==4}{
            let mut accumulated = 0u32;
            for n in 0u32..4 { skip_even!(n); accumulated += n; }
            accumulated
        }
    "#,
    );
    let error = diagnostic(
        r#"
        macro_rules! incomplete { () => {{ let unset:u32; unset }} }
        #[contract] pub fn run()->u32 { incomplete!() }
    "#,
    );
    assert!(error.contains("initializer"), "{error}");
}

#[test]
fn generated_methods_keep_receivers_distinct_from_named_arguments() {
    model(
        r#"
        struct Quote { amount:u32 }
        macro_rules! total {
            ($item:expr, $fee:expr) => {{
                let amount=$item.amount;
                amount+$fee
            }}
        }
        impl Quote {
            fn charge(&self,amount:u32)->u32 { total!(self, amount) }
        }
        #[contract] pub fn run()->u32 ensures{result==12}{
            let q=Quote{amount:7u32};
            q.charge(5u32)
        }
    "#,
    );
    let error = diagnostic(
        r#"
        macro_rules! make { () => { #[contract] pub fn run(_:u32)->u32 { 1 } } }
        make!();
    "#,
    );
    assert!(error.contains("named contract argument"), "{error}");
}

#[test]
fn generated_labels_bind_only_their_own_continue_target() {
    model(
        r#"
        macro_rules! count { ($end:expr) => {{
            let mut n=0u32;
            'again: for i in 0u32..$end {
                if i==1 {continue 'again;}
                n+=1;
            }
            n
        }} }
        #[contract] pub fn run()->u32 ensures{result==2}{count!(3)}
    "#,
    );
    model(
        r#"
        macro_rules! tally { () => {{
            let mut total = 0u32;
            'row: for row in 0u32..3 {
                for col in 0u32..3 {
                    if col == 0 { continue; }
                    if row == 1 { continue 'row; }
                    total += col;
                }
            }
            total
        }} }
        #[contract] pub fn run() -> u32 ensures { result == 6 } { tally!() }
    "#,
    );
}
