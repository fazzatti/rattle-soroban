//! A mutable closure environment is stable across direct calls and
//! reborrows. Passing a Copy closure by value snapshots that environment.
use crate::{diagnostic, model, proof_error};

#[test]
fn copied_move_callbacks_start_at_the_current_value_but_evolve_independently() {
    let source = r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut private=0u32;
            let mut next=move |amount:u32|{private+=amount;private};
            let first=next(1);
            let a=Some(3u32).map(next).unwrap();
            let b=Some(3u32).map(next).unwrap();
            let borrowed=&mut next;
            let c=Some(2u32).map(borrowed).unwrap();
            let d=next(1);
            first==1 && a==4 && b==4 && c==3 && d==4
        }
    "#;
    model(source);
    let err = proof_error(&source.replace("b==4", "b==7"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn nested_moves_copy_prior_callback_state_and_an_iterator_copies_once() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut n=1u32;
            let mut next=move |amount:u32|{n+=amount;n};
            let mut nested=move |amount:u32|next(amount);
            let x=next(1);
            let y=nested(3);
            let z=next(4);
            let row=[1u32,2,3].map(next);
            x==2 && y==4 && z==6 && row[0]==7 && row[1]==9 && row[2]==12 &&
                next(1)==7 && nested(1)==5
        }
    "#,
    );
}

#[test]
fn assignment_clone_and_forwarding_each_keep_their_own_environment() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut n=0u32;
            let mut original=move ||{n+=1;n};
            let mut one=original;
            let mut two=original.clone();
            let mut nested=move||{one()+one()};
            let a=one();
            let b=two();
            let c=nested();
            let d=true.then(move||one()).unwrap();
            a==1 && b==1 && c==3 && d==2 && original()==1 && one()==2
        }
    "#,
    );
}

#[test]
fn lexical_shadowing_does_not_capture_an_unrelated_guard() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut row=[1u32];
            let held=row.get_mut(0);
            let add=|held:u32|held+1;
            let read=||{let held=6u32;held};
            *held.unwrap()=add(read());
            row[0]==7
        }
    "#,
    );
    let bad = diagnostic(
        r#"
        #[contract]pub fn run(){
            let mut n=1u32;
            let r=&mut n;
            let mut increment=||*r+=1;
            let mut again=||increment();
            n=2;
            again();
        }
    "#,
    );
    assert!(bad.contains("borrowed"), "{bad}");
}

#[test]
fn typed_and_inferred_higher_order_parameters_specialize_at_each_call() {
    model(
        r#"
        fn run_twice<T,F>(x:T,mut f:F)->T where F:FnMut(T)->T{
            let first=f(x);
            f(first)
        }
        fn convert<T,U,F:FnOnce(T)->U>(n:T,f:F)->U{f(n)}
        fn once<T>(v:T,edit:impl Fn(T)->T)->T{edit(v)}
        fn step(n:u32)->u32{n+1}
        #[contract]pub fn run()->bool ensures{result}{
            let mut fees=0u32;
            let amount=run_twice(4u32,|n|{fees+=1;n+fees});
            let inverted=once(false,|flag|!flag);
            let tag:bool=convert(9u32,|x|x==9);
            let exact=convert(2u32,|n:u32|->u32{n+3});
            let n=run_twice::<u32,_>(2,step);
            amount==7 && fees==2 && inverted && tag && exact==5 && n==4
        }
    "#,
    );
}

#[test]
fn callback_captures_observe_argument_order_and_keep_the_owners_of_borrows() {
    model(
        r#"
        fn combine(first:u32,f:impl FnOnce(u32)->u32,last:u32)->u32{f(first)+last}
        fn edit(value:&mut u32, f:impl FnOnce(&mut u32)){f(value)}
        fn pick<T,F:Fn(&T)->bool>(value:T,f:F)->bool{f(&value)}
        #[contract]pub fn run()->bool ensures{result}{
            let mut n=0u32;
            let amount=combine({n=3;1},move |x| n+x,{n=7;n});
            let mut other=5u32;
            edit(&mut other,|x| *x+=2);
            amount==11 && n==7 && other==7 && pick(8u32,|x|*x==8)
        }
    "#,
    );
}

#[test]
fn callback_forwarding_preserves_a_single_callers_alias_or_move_snapshot() {
    model(
        r#"
        fn apply<T,F:FnOnce(T)->T>(x:T,f:F)->T{f(x)}
        fn forward<T>(x:T,f:impl Fn(T)->T)->T{apply(x,f)}
        fn repeat<F:FnMut(u32)->u32>(mut f:F)->u32{f(1)+f(2)}
        #[contract]pub fn run()->bool ensures{result}{
            let mut private=2u32;
            let mut next=move|x:u32|{private+=x;private};
            let by_value=repeat(next);
            let first=next(1);
            let borrowed=repeat(&mut next);
            let last=next(1);
            by_value==8 && first==3 && borrowed==10 && last==7 &&
                forward(true,|f|!f)==false
        }
    "#,
    );
}

#[test]
fn private_callback_parameters_leave_only_the_declared_sdk_entries() {
    use rattle_soroban::{compile_unverified, inspect_sdk_wasm};
    let source = include_str!("../../parity/transforms/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/transforms/contract.rt"));
    let body = source
        .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
        .unwrap();
    model(body);
    let error = proof_error(&body.replace(
        "result.2 == result.1",
        "result.2 == balance.saturating_add(3)",
    ));
    assert!(error.contains("ensures"), "{error}");
    let module = compile_unverified(source).unwrap();
    assert_eq!(module.wasm, compile_unverified(reference).unwrap().wasm);
    let metadata = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(metadata.functions.len(), 3);
    assert_eq!(metadata.specification.len(), 3);
}

#[test]
fn invalid_callback_bounds_and_turbofish_are_diagnosed_at_the_declaration_or_call() {
    for (def, message) in [
        ("fn f<F:Fn>(a:F){}", "declare a callback"),
        ("fn f<F:foreign::Fn()>(a:F){}", "ordinary Fn"),
        ("fn f<F:'static+Fn()>(a:F){}", "ordinary Fn"),
        ("fn f<F:Fn()+Copy>(a:F){}", "ordinary Fn"),
        ("fn f<F>(a:F)where F:Fn(),F:Fn(){}", "one named"),
        ("fn f<F:Fn()>(a:F)where F:Fn(){}", "one named"),
        ("fn f<F:Copy>(a:F)where F:Fn(){}", "one named"),
        ("fn f<F:Fn()=u32>(a:F){}", "one named"),
        ("fn f(a:u32)where u32:Fn(){}", "one named"),
        ("fn f<F:Fn()>(){}", "one named"),
        ("fn f(_:impl Fn()){}", "one named"),
        ("fn f(ref g:impl Fn()){}", "one named"),
        ("fn f(self){}", "named contract argument"),
    ] {
        let bad = diagnostic(&format!("{def} #[contract]pub fn run(){{}}"));
        assert!(bad.contains(message), "{def} returned {bad}");
    }
    for (params, message) in [("u32,u32", "use _"), ("u32", "include _")] {
        let bad=diagnostic(&format!("fn f<T,F:Fn(T)->T>(x:T,a:F)->T{{a(x)}} #[contract]pub fn run()->u32{{f::<{params}>(1,|x|x)}}"));
        assert!(bad.contains(message), "{params} returned {bad}");
    }
}

#[test]
fn callback_cardinality_mutability_and_type_are_checked_before_codegen() {
    for (def, body, message) in [
        (
            "fn f(g:impl FnOnce()->u32)->u32{g()+g()}",
            "f(||1)",
            "only be invoked once",
        ),
        (
            "fn f(g:impl FnOnce(u32)->u32)->u32{[1u32,2].map(g)[0]}",
            "f(|x|x)",
            "only be invoked once",
        ),
        ("fn f(g:impl FnMut()->u32)->u32{g()}", "f(||1)", "with mut"),
        (
            "fn f(g:impl Fn()->u32)->u32{g()}",
            "let mut n=0u32;f(||{n+=1;n})",
            "cannot mutate captured",
        ),
        (
            "fn f(g:impl Fn(&mut u32,u32)->u32)->u32{0}",
            "f(|x,y|*x+y)",
            "mutable callback argument last",
        ),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{g(1)}",
            "f(|x:bool|1u32)",
            "callback bound",
        ),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{g(1)}",
            "f(|x:&u32|*x)",
            "callback bound",
        ),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{g(1)}",
            "f(|x|->bool{x==1})",
            "closure return",
        ),
        ("fn f(g:impl Fn(u32)->u32)->u32{g(1)}", "f(||1)", "callback"),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{g(1)}",
            "f(1u32)",
            "pass a named",
        ),
        (
            "fn inner(g:impl Fn()->u32)->u32{g()} fn f(g:impl FnOnce()->u32)->u32{inner(g)}",
            "f(||1)",
            "bound does not permit",
        ),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{g(1)}",
            "let id=|x|x;let b=id(true);f(id)",
            "one inferred signature",
        ),
    ] {
        let bad = diagnostic(&format!("{def} #[contract]pub fn run()->u32{{{body}}}"));
        assert!(bad.contains(message), "{def} {body} returned {bad}");
    }
}

#[test]
fn shared_callbacks_allow_local_mutation_but_reject_hidden_capture_mutation() {
    model(
        r#"
        fn observe(v:&mut u32,f:impl Fn(u32)->u32)->u32{f({*v=5;*v})}
        fn update(f:impl Fn(&mut u32))->u32{let mut n=1u32;f(&mut n);n}
        struct Batch(u32);
        impl Batch{fn adjust<F:Fn(u32)->u32>(&self,f:F)->u32{f(self.0)}}
        #[contract]pub fn run()->bool ensures{result}{
            let mut base=0u32;
            let inc=|n|n+1;
            let v=observe(&mut base,&inc);
            let k=update(|x|*x+=2);
            v==6 && base==5 && k==3 && Batch(k).adjust(inc)==4
        }
    "#,
    );
    for (def, body, message) in [
        (
            "fn f(g:impl Fn()->u32)->u32{g()}",
            "let mut n=1u32;let mut count=move||{n+=1;n};f(move||count())",
            "cannot mutate captured",
        ),
        (
            "fn f(g:impl Fn(&u32)->u32)->u32{g(1u32)}",
            "f(|v|*v)",
            "reference mode",
        ),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{g(&1u32)}",
            "f(|v|v)",
            "reference mode",
        ),
    ] {
        let bad = diagnostic(&format!("{def} #[contract]pub fn run()->u32{{{body}}}"));
        assert!(bad.contains(message), "{def} {body} returned {bad}");
    }
}

#[test]
fn lexical_analysis_under_match_for_and_macro_preserves_only_free_names() {
    model(
        r#"
        fn get(f:impl Fn()->u32)->u32{f()}
        #[contract]pub fn run()->bool ensures{result}{
            let mut row=[1u32];
            let held=row.get_mut(0);
            let value=Some(3u32);
            let threshold=2u32;
            let read=||{
                let mut total=match value {Some(held)=>held,None=>1};
                for held in [2u32,3]{total+=held;}
                assert!(total>=threshold);
                total
            };
            *held.unwrap()=get(read);
            row[0]==8
        }
    "#,
    );
}

#[test]
fn copied_callback_owns_its_capacity_and_mutable_snapshot() {
    model(
        r#"
        use alloc::vec::Vec;
        fn repeat(mut f:impl FnMut(u32)->usize)->u32{let _=f(1);f(2) as u32}
        #[contract]pub fn run()->bool ensures{result}{
            let mut items=Vec::<u32>::with_capacity(3);
            let value=repeat(move |x|{items.push(x);items.capacity()+items.len()});
            value==5
        }
    "#,
    );
}

#[test]
fn forwarding_a_borrow_reuses_the_environment_while_the_generic_value_is_affine() {
    model(
        r#"
        fn run_once<F:FnOnce(u32)->u32>(f:F)->u32{f(2)}
        fn forward(mut f:impl FnMut(u32)->u32)->u32{
            let first=run_once(&mut f);
            let second=(&mut f)(1);
            let row=[3u32,4].map(&mut f);
            first+second+row[0]+row[1]+f(5)
        }
        fn map<T,U,F>(x:T,f:F)->U where T:Copy,F:core::ops::Fn(T)->U{f(x)}
        fn even(n:u32)->bool{n%2==0}
        #[contract]pub fn run()->bool ensures{result}{
            let mut balance=0u32;
            let sum=forward(|n|{balance+=n;balance});
            let is_even=map(8,even);
            sum==36 && balance==15 && is_even
        }
    "#,
    );
    for (def, message) in [
        (
            "fn f(g:impl Fn(u32)->u32)->u32{let n=run_once(g);g(n)}",
            "moved callback",
        ),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{run_once(g)+run_once(g)}",
            "cannot be reused",
        ),
        (
            "fn f(g:impl FnOnce(u32)->u32)->u32{run_once(&g)}",
            "does not permit this borrow",
        ),
        (
            "fn f(g:impl FnMut(u32)->u32)->u32{run_once(&g)}",
            "does not permit this borrow",
        ),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{let n=run_once(g);run_once(&g)+n}",
            "does not permit this borrow",
        ),
        (
            "fn f(g:impl Fn(u32)->u32)->u32{let mut n=0u32;for _ in [1u32,2]{n+=run_once(g);}n}",
            "cannot be reused",
        ),
    ] {
        let bad=diagnostic(&format!("fn run_once<F:FnOnce(u32)->u32>(f:F)->u32{{f(2)}} {def} #[contract]pub fn run()->u32{{f(|v|v)}}"));
        assert!(bad.contains(message), "{def} returned {bad}");
    }
}

#[test]
fn an_implicit_callback_argument_requires_an_expression_and_an_exact_named_signature() {
    for (def, body, message) in [
        (
            "fn consume(f:impl Fn(u32)->u32)->u32{f(1)}",
            "Some(1u32).map(consume).unwrap()",
            "directly to this helper",
        ),
        (
            "fn consume(f:impl Fn(u32)->u32)->u32{f(1)} fn several(n:u32,k:u32)->u32{n+k}",
            "consume(several)",
            "several",
        ),
        (
            "fn consume(f:impl Fn(u32)->u32)->u32{f(1)} fn flag(n:u32)->bool{n>1}",
            "consume(flag)",
            "inferred signature",
        ),
        (
            "fn consume(f:impl Fn()->u32)->u32{f()}",
            "let mut n=1u32;let r=&mut n;consume(||{*r+=1;*r})",
            "cannot mutate captured",
        ),
    ] {
        let bad = diagnostic(&format!("{def} #[contract]pub fn run()->u32{{{body}}}"));
        assert!(bad.contains(message), "{def} {body} returned {bad}");
    }
}

#[test]
fn output_only_parameters_accept_unannotated_comparisons_casts_and_composite_values() {
    model(
        r#"
        fn map<T,U,F:Fn(T)->U>(v:T,f:F)->U{f(v)}
        fn pair<T,U,F:Fn(T)->(T,U)>(v:T,f:F)->(T,U){f(v)}
        fn run<T,G:Fn(),F:Fn()->u32,H:Fn(u32)->T>(start:G,get:F,h:H)->T{start();h(get())}
        #[contract]pub fn run_all()->bool ensures{result}{
            let test=map(8i32,|n|n>0);
            let casted=map(12u32,|n|n as i64);
            let double=map(6u32,|n|{2*n});
            let flag=map(7u32,|_|true);
            let flat=map(4u32,|_|9i64);
            let (n,adult)=pair(21u32,|v|(v,v>=18));
            let val=run(||{},||2u32,|x:u32|x<<1);
            let mark=map(1u32,|_|'A');
            test && casted==12 && double==12 && flag && flat==9 && n==21 && adult && val==4 && mark=='A'
        }
    "#,
    );
    for expr in ["|x|{let y=x;y}", "|v|v+=1", "|_|2.0", "|_|unknown()"] {
        let err=diagnostic(&format!("fn apply<T,U,F:Fn(T)->U>(x:T,f:F)->U{{f(x)}} #[contract]pub fn run(){{let x=apply(7u32,{expr});}}"));
        assert!(err.contains("cannot infer U"), "{expr} returned {err}");
    }
}

#[test]
fn forwarding_a_reference_by_value_still_invokes_the_original_environment() {
    let source = r#"
        fn tick(mut f:impl FnMut(u32)->u32)->u32{f(4)}
        fn forward(f:impl FnMut(u32)->u32)->u32{tick(f)}
        #[contract]pub fn run()->bool ensures{result}{
            let mut state=1u32;
            let mut next=move |n:u32|{state+=n;state};
            let a=forward(&mut next);
            let b=next(1);
            let c=Some(2u32).map(&mut next).unwrap();
            a==5 && b==6 && c==8 && next(1)==9
        }
    "#;
    model(source);
    let err = proof_error(&source.replace("b==6", "b==2"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn callback_handles_retain_the_environment_and_shared_aliases() {
    let source = crate::contract(
        r#"
        fn read<F:Fn()->u32>(f:F)->u32{f()}
        #[contract]pub struct C;
        #[contractimpl]impl C{
            pub fn now(e:Env)->u32{
                let get=||e.ledger().sequence();
                let r=&get;
                read(r)
            }
        }
    "#,
    );
    let bytes = rattle_soroban::compile_unverified(&source).unwrap();
    let spec = rattle_soroban::inspect_sdk_wasm(&bytes.wasm).unwrap();
    assert_eq!(spec.specification.len(), 1);

    for (body, message) in [
        ("let f:u32=||1u32;", "fresh name"),
        (
            "let mut n=0u32;let mut f=||{n+=1;n};let r=&f;let _=r();",
            "cannot mutate captured",
        ),
        (
            "let mut a=[1u32];let guard=a.get_mut(0);let f=||guard.unwrap();",
            "before capturing",
        ),
    ] {
        let msg = diagnostic(&format!("#[contract]pub fn run(){{{body}}}"));
        assert!(msg.contains(message), "{body} returned {msg}");
    }
}

#[test]
fn shared_reference_aliases_are_copy_even_without_a_copy_bound_on_the_callable() {
    model(
        r#"
        fn use_once(f:impl FnOnce(u32)->u32)->u32{f(1)}
        fn sample(f:impl Fn(u32)->u32)->u32{
            let read=&f;
            use_once(read)+use_once(read)+f(2)
        }
        fn revise(mut f:impl FnMut(u32)->u32)->u32{
            let r=&mut f;
            use_once(r)+f(2)
        }
        #[contract]pub fn run()->bool ensures{result}{
            let mut row=[0u32];
            let guard=row.get_mut(0);
            let value=Some(2u32);
            let fee=1u32;
            let price=sample(|x|if let Some(guard)=value {x+guard} else {x+fee});
            *guard.unwrap()=price;
            let mut k=0u32;
            let total=revise(|t|{k+=t;k});
            row[0]==10 && total==4 && k==3
        }
    "#,
    );
}
