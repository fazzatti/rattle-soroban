use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::compile_unverified;

#[test]
fn each_concrete_argument_list_has_exactly_one_lowered_body() {
    let source = r#"
        fn pick<T>(take:bool,a:T,b:T)->T {if take {a} else {b}}
        #[contract] pub fn run(t:bool,u:u32,i:i64)->(u32,i64,u32)
            ensures {result.0==if t{u}else{0}}
            ensures {result.1==if t{0}else{i}}
            ensures {result.2==result.0}
        {
            let x = pick(t,u,0);
            (x,pick::<i64>(t,0,i),pick::<_>(t,u,0))
        }
    "#;
    model(source);
    let wasm = compile_unverified(&contract(source)).unwrap().wasm;
    let explicit=source.replace("fn pick<T>(take:bool,a:T,b:T)->T {if take {a} else {b}}","")
        .replace("pick::<i64>","pick_i").replace("pick::<_>","pick_u").replace("pick(","pick_u(")
        + "fn pick_u(take:bool,a:u32,b:u32)->u32 {if take{a}else{b}} fn pick_i(take:bool,a:i64,b:i64)->i64 {if take{a}else{b}}";
    let expected = compile_unverified(&contract(&explicit)).unwrap();
    assert_eq!(wasm, expected.wasm);
    let e = proof_error(&source.replace("result.2==result.0", "result.2!=result.0"));
    assert!(e.contains("ensures"), "{e}");
}

#[test]
fn inference_uses_later_arguments_nested_shapes_and_return_types() {
    model(
        r#"
        fn first<T: Copy>(a:T,_b:T)->T{a}
        fn unpack<T,U>(pair:(T,U))->T{pair.0}
        fn or<T>(v:Option<T>,default:T)->T{v.unwrap_or(default)}
        fn zero<A:Default>()->A{A::default()}
        fn nested<T:Clone>(item:&T)->T{item.clone()}
        #[contract] pub fn run(x:u64)->u64 ensures {result==x} {
            let z:u64=zero();
            let pair = (or(None,x),true);
            let start = first((0),x);
            unpack(pair)+start+z+nested(&0u64)
        }
    "#,
    );
}

#[test]
fn specialization_reaches_helpers_patterns_and_const_sized_inputs() {
    model(
        r#"
        fn pass<T>(x:T)->T{x}
        fn width<const N:usize>(v:BytesN<N>)->u32{
            let _=pass::<BytesN<N>>(v);
            N as u32
        }
        fn limit<const N:u32,T:Ord>(x:T,y:T)->T{if N==0 {x} else {x.min(y)}}
        fn bounded<T:Ord>(x:T,cap:T)->T{limit::<1,T>(x,cap)}
        #[contract]pub fn run(v:BytesN<16>,x:u32)->u32
            ensures {result==if x<16{x}else{16}} {
                bounded(x,width(v))
            }
    "#,
    );
}

#[test]
fn generic_helpers_can_be_associated_callbacks_and_receive_the_callers_environment() {
    model(
        r#"
        use soroban_sdk::{contract,contractimpl,Env};
        #[contract]pub struct Test;
        #[contractimpl]impl Test {
            fn keep<T>(x:T)->T{x}
            fn total<T:core::ops::Add<Output=T>>(x:T,y:T)->T{x+y}
            fn collect<T>(e:&Env,n:T)->Vec<T> where T:Clone+IntoVal<Env,Val>+TryFromVal<Env,Val> { vec![e,n] }
            pub fn run(e:Env,n:Option<u32>)->u32 ensures {result==1} {
                let value=n.map(Self::keep).unwrap_or(7u32);
                let row = Self::collect(&e,Self::total(value,0u32));
                row.len()
            }
        }
    "#,
    );
}

#[test]
fn storage_helpers_discharge_only_the_sdk_conversion_error_debug_bound() {
    let src = r#"
        use core::fmt::Debug;
        use soroban_sdk::{contract,contractimpl,Env,Val,IntoVal,TryFromVal};
        fn read<K,V>(e:&Env,key:&K)->Option<V>
        where V::Error:Debug, K:IntoVal<Env,Val>, V:TryFromVal<Env,Val> {
            e.storage().persistent().get(key)
        }
        #[contract]pub struct Test;
        #[contractimpl]impl Test {
            pub fn run(e:Env,k:u32,n:u32)->bool
            reads {persistent[k]} modifies {persistent[k]}
            ensures {result && persistent[k] == Some(n)} {
                let entries=e.storage().persistent();
                entries.remove(&k);
                let missing=read::<_,u32>(&e,&k).is_none();
                entries.set(&k,&n);
                let present:Option<u32>=read(&e,&k);
                missing && present == Some(n)
            }
        }
    "#;
    model(src);
    let wrong = proof_error(&src.replace("ensures {result", "ensures {!result"));
    assert!(wrong.contains("ensures"), "{wrong}");
    let compile = |body: &str| compile_unverified(&contract(body)).unwrap().wasm;
    let expected = compile(&src.replace("V::Error:Debug,", ""));
    for projection in [
        "V::Error:Debug",
        "V::Error:core::fmt::Debug",
        "<V as soroban_sdk::TryFromVal<soroban_sdk::Env,Val>>::Error:Debug",
        "<V as TryFromVal<Env,Val>>::Error:Debug,V:soroban_sdk::TryIntoVal<Env,Val>",
    ] {
        let variant = src.replace("V::Error:Debug", projection);
        assert_eq!(compile(&variant), expected, "{projection}");
    }
    let inline = src
        .replace("read<K,V>", "read<K,V:TryFromVal<Env,Val>>")
        .replace(", V:TryFromVal<Env,Val>", "");
    assert_eq!(compile(&inline), expected);
    let aliased = inline
        .replace("fmt::Debug;", "fmt::Debug as Printable;")
        .replace("Error:Debug", "Error:Printable")
        .replace("TryFromVal};", "TryFromVal as Decode};")
        .replace(":TryFromVal<", ":Decode<");
    assert_eq!(compile(&aliased), expected);
}

#[test]
fn unproved_ambiguous_or_unrelated_associated_error_bounds_are_rejected() {
    for constraints in [
        "T::Error:Debug",
        "T:IntoVal<Env,Val>,T::Error:Debug",
        "T:TryFromVal<Env,Val>,U::Error:Debug",
        "T:TryFromVal<Env,Val>,T::Error:Clone",
        "T:TryFromVal<Env,Val>,T::Error:Debug+Copy",
        "T:TryFromVal<Env,Val>,T::Error:?Debug",
        "T:TryFromVal<Env,Val>,T::Error:other::Debug",
        "T:TryFromVal<Env,Val>,T::Error<u32>:Debug",
        "T:TryFromVal<Env,Val>,T<u32>::Error:Debug",
        "T:TryFromVal<Env,Val>,T::Value::Error:Debug",
        "T:TryFromVal<Env,Val>,T:TryIntoVal<Env,Val>,T::Error:Debug",
        "T:TryFromVal<Env,Val>+FromXdr,T::Error:Debug",
        "T:TryFromVal<Env,Val>,<T as TryFromVal<Env,u32>>::Error:Debug",
        "T:TryFromVal<Env,Val>,<T as TryIntoVal<Env,Val>>::Error:Debug",
        "T:TryFromVal<Env,Val>,<(T,T) as TryFromVal<Env,Val>>::Error:Debug",
        "T:TryFromVal<Env,Val>,<Vec<T> as TryFromVal<Env,Val>>::Error:Debug",
        "T:TryFromVal<Env,Val>,<U as TryFromVal<Env,Val>>::Error:Debug",
    ] {
        let message = diagnostic(&format!("fn read<T,U>() where {constraints} {{}}"));
        assert!(
            message.contains("associated error"),
            "{constraints}: {message}"
        );
    }
    for ambiguous in [
        "fn read<T:TryFromVal<Env,Val>,Debug>() where T::Error:Debug {}",
        "fn read<T:TryFromVal<Env,Val>,TryFromVal>() where T::Error:Debug {}",
        "trait Debug{} impl Debug for Item{} fn read<T:TryFromVal<Env,Val>>() where T::Error:Debug {}",
        "trait Other{type Error;} impl Other for Item{type Error=u32;} fn read<T:TryFromVal<Env,Val>+Other>() where T::Error:Debug {}",
    ] {
        let shadow = diagnostic(&format!("struct Item(u32); {ambiguous} #[contract]pub fn run(){{}}"));
        assert!(shadow.contains("associated error"), "{ambiguous}: {shadow}");
    }
}

#[test]
fn matching_a_generic_result_does_not_turn_a_contract_error_into_a_success() {
    model(
        r#"
        #[contracterror]enum Fail{Limit=4}
        fn value<T,E>(x:Result<T,E>)->Option<T>{x.ok()}
        #[contract]pub fn test(flag:bool,n:u32)->Option<u32>
            ensures {result.is_some()==flag}
        {
            let item:Result<u32,Fail>=if flag {Ok(n)} else {Err(Fail::Limit)};
            value(item)
        }"#,
    );
}

#[test]
fn unsupported_or_ambiguous_specializations_are_explicit_errors() {
    for (source, reason) in [
        ("fn f<T,T>(){}", "duplicate or reserved generic"),
        ("fn f<u32>(){}", "duplicate or reserved generic"),
        ("fn f<const N:i64>(){}", "type u32 or usize"),
        ("fn f<T=bool>(){}", "use type parameters"),
        ("fn f<T:Unknown>(x:T){}", "unsupported generic bound"),
        ("fn f<T:other::Ord>(){}", "unsupported generic bound"),
        ("fn f<T:?Sized>(){}", "unsupported generic bound"),
        ("fn f<T:'a>(){}", "unsupported generic bound"),
        ("fn f<T>() where X:Copy{}", "where clauses"),
        ("fn f<T>() where (T,T):Copy{}", "where clauses"),
        ("fn __rattle_mono0(){}", "reserved declaration"),
        ("fn f<T>(){} #[contract]pub fn g(){f();}", "cannot infer T"),
        (
            "fn f<T>(){} #[contract]pub fn g(){f::<u32,u64>();}",
            "expected 1 generic",
        ),
        (
            "fn f<T>(){} #[contract]pub fn g(){f::<'static>();}",
            "concrete type",
        ),
        (
            "fn f<const N:u32>(){} #[contract]pub fn g(){f::<u32>();}",
            "wrong kind",
        ),
        (
            "fn f<T>(x:T){} #[contract]pub fn g(){f::<u32>(true);}",
            "expected U32",
        ),
        (
            "fn f<T:Copy>(x:T){} #[contract]pub fn g(x:Address){f(x);}",
            "does not implement Copy",
        ),
        (
            "fn f<T>(x:T)->T{x} #[contract]pub fn g()->u64{f::<u32>(1)}",
            "conflicting values",
        ),
        (
            "fn f<T>(e:Env){} #[contract]pub fn g(){f::<u32>();}",
            "caller's Env",
        ),
        (
            "fn f<T>(self){} #[contract]pub fn g(){f(1);}",
            "named arguments",
        ),
        (
            "#[instance]static K:u32;fn f<T>(K:T){} #[contract]pub fn g(){f(1);}",
            "argument shadows",
        ),
        (
            "fn f<T>(x:T){} #[contract]pub fn g(){other::f(1);}",
            "unknown function",
        ),
    ] {
        let error = diagnostic(source);
        assert!(error.contains(reason), "{source}: {error}");
    }
}

#[test]
fn type_aliases_expand_at_their_use_site_and_keep_the_underlying_abi() {
    let code = r#"
        type Pair<A,B>=(A,B);
        type Maybe<T>=Option<T>;
        type Page<T>=Vec<Maybe<T>>;
        type Digest<const W:usize>=BytesN<W>;
        #[contract]pub fn f(n:Page<u32>,d:Digest<8>)->Pair<u32,Digest<8>> {(n.len(),d)}
    "#;
    let ordinary =
        "#[contract]pub fn f(n:Vec<Option<u32>>,d:BytesN<8>)->(u32,BytesN<8>) {(n.len(),d)}";
    let compile = |body| compile_unverified(&contract(body)).unwrap().wasm;
    assert_eq!(compile(code), compile(ordinary));
    for (src, err) in [
        (
            "type Page<T>=Vec<T>; type Bad=Page<_>;",
            "supply all concrete",
        ),
        (
            "type Page<T>=Vec<T>; type Bad=Page<u32,i32>;",
            "expected 1 generic",
        ),
        ("type Page<T:Ord>=Vec<T>;", "declare bounds on functions"),
        ("type Page<T>=Page<T>; type Bad=Page<u32>;", "recursive"),
        (
            "type Page<T>=Page<(T,T)>; type Bad=Page<u32>;",
            "excessively large",
        ),
        ("type Page<T>=Option<T> where T:Copy;", "expected"),
        ("type Page<T> where T: Copy=Vec<T>;", "concrete"),
    ] {
        let message = diagnostic(src);
        assert!(message.contains(err), "{src}: {message}");
    }
}

#[test]
fn immutable_lifetimes_const_forwarding_and_bounds_are_checked_after_substitution() {
    model(
        r#"
        fn borrowed<'a,T:Copy>(x:&'a T)->T{*x}
        fn through<const W:u32>()->u32{limit::<W>()}
        fn limit<const W:u32>()->u32{W}
        fn negative<T:core::ops::Neg<Output=T>>(n:T)->T{-n}
        fn flip<T:core::ops::Not<Output=T>>(n:T)->T{!n}
        #[contract]pub fn run(x:u32)->bool ensures {result}{
            let z=borrowed(&x);
            z==x && flip(false) && negative(-1i32)==1 && through::<7>()==7
        }"#,
    );
    for (source, expected) in [
        ("fn bad<'a:'b,'b>(a:&'a u32){}", "distinct unbounded"),
        ("fn bad<'a,'a>(){}", "distinct unbounded"),
        ("fn bad(a:&'a u32){}", "undeclared lifetime"),
        (
            "fn bad<T:core::ops::Add<Output=u32>>(){}",
            "unsupported generic bound",
        ),
        (
            "fn bad<T:core::ops::Not<Output=T>>(){} #[contract] pub fn f(){bad::<Address>();}",
            "does not implement Not",
        ),
        (
            "fn bad<T:core::ops::Neg<Output=T>>(){} #[contract] pub fn f(){bad::<u32>();}",
            "does not implement Neg",
        ),
    ] {
        let error = diagnostic(source);
        assert!(error.contains(expected), "{source}: {error}");
    }
}

#[test]
fn generic_views_macros_and_argument_order_survive_specialization() {
    model(
        r#"
        #[view] fn id<T>(x:T)->T {x}
        fn left<T>(x:T,_y:T)->T{x}
        fn checked<const N:u32>(x:u32)->u32{assert!(x<=N);x}
        #[contract]pub fn test(n:u32)->u32
            requires {n<=6}
            ensures {result==id(n)} {
                let mut mark=0u32;
                let first=left({mark+=1;n},{mark+=1;mark});
                let later = id(first);
                checked::<6>(later)
            }
    "#,
    );
}

#[test]
fn a_concrete_type_parameter_may_be_a_copyable_tuple_union_or_result() {
    model(
        r#"
        #[contracttype] #[derive(Clone,Copy)] struct Point{ x:u32 }
        #[contracterror] #[derive(Clone,Copy)] enum Rejected{Missing=1}
        fn copy<T:Copy>(x:T)->T{x}
        #[contract]pub fn test(n:u32)->u32 ensures {result==n} {
            let point=Point{x:n};
            let item:Result<u32,Rejected>=Ok(n);
            let value=copy((Some(point),item));
            let _:()=copy(());
            value.0.unwrap().x
        }
    "#,
    );
}

#[test]
fn bound_the_number_of_specializations_before_emitting_any_wasm() {
    let calls = (0..257)
        .map(|i| format!("one::<{i}>();"))
        .collect::<String>();
    let source = format!("fn one<const N:u32>()->u32{{N}} #[contract]pub fn f(){{{calls}}}");
    let error = diagnostic(&source);
    assert!(error.contains("excessive specialization"), "{error}");
}

#[test]
fn explicit_and_inferred_nested_shapes_do_not_lose_the_host_error_type() {
    model(
        r#"
        #[contract] pub struct Pack;
        #[contracterror] enum Error{Bad=1}
        #[contractimpl] impl Pack {
            fn identity<T>(item:T)->T{item}
            fn limit<T>(v:BytesN<4>,n:T)->T{n}
            pub fn run(v:BytesN<4>,m:Map<u32,Vec<u64>>,a:Vec<u64>,n:u32)->u32
                ensures {result==n}{
                let _=Pack::identity(m);
                let _=Self::identity(a);
                let item:Result<u32,soroban_sdk::Error>=Ok(n);
                let _=Pack::identity(item);
                Self::limit(v,n)
            }
        }
    "#,
    );
}

#[test]
fn ill_formed_bounds_sizes_and_macro_bodies_fail_during_specialization() {
    for (src, why) in [
        ("fn f<T>() where 'x:'y{}", "where clauses"),
        ("fn f<T>(n:T) ensures{true}{}", "public entry"),
        (
            "fn f<const N:usize>(v:BytesN<(u32,u32)> ){} #[contract]pub fn run(v:BytesN<8>){f(v);}",
            "cannot infer",
        ),
        (
            "fn f<T>(n:T){assert!(n==);} #[contract]pub fn run(){f(false);}",
            "expected",
        ),
    ] {
        let e = diagnostic(src);
        assert!(e.contains(why), "{src}: {e}");
    }
}
