//! A selected TryFromVal or TryIntoVal impl determines its own error.
//! In these calls the surrounding Boolean expression supplies no hint.
use super::*;

const HELPERS: &str = r#"
    use core::convert::Infallible;
    use soroban_sdk::{contract,contractimpl,ConversionError,Env,Error,Map,TryFromVal,TryIntoVal,Val};
    fn checked<T,E>(e:&Env,t:T)->Result<Val,E>
        where T:TryIntoVal<Env,Val,Error=E> {
        t.try_into_val(e)
    }
    fn decoded<T,E>(e:&Env,raw:&Val,_shape:T)->Result<T,E>
        where T:TryFromVal<Env,Val,Error=E> {
        T::try_from_val(e,raw)
    }
    #[contract] pub struct Codec;
"#;

fn bytes(src: &str) -> Vec<u8> {
    compile_unverified(&contract(src)).unwrap().wasm
}

#[test]
fn a_boolean_observation_needs_no_explicit_error_or_return_annotation() {
    let src = format!(
        r#"{HELPERS}
        #[contractimpl] impl Codec {{
            pub fn round(e:Env,n:u32)->bool reads {{}} ensures {{result}} {{
                let raw=checked(&e,n).unwrap();
                checked::<_,_>(&e,n).is_ok() && decoded(&e,&raw,n).unwrap()==n
                    && decoded::<_,_>(&e,&raw,false).is_err()
            }}
        }}"#
    );
    model(&src);
    assert!(proof_error(&src.replace("ensures {result}", "ensures {!result}")).contains("ensures"));
    let explicit = src
        .replace("::<_,_>", "::<_,ConversionError>")
        .replace("checked(&e", "checked::<_,ConversionError>(&e")
        .replace("decoded(&e", "decoded::<_,ConversionError>(&e");
    assert_eq!(bytes(&src), bytes(&explicit));
    for call in ["checked", "decoded"] {
        let bad = src.replace(&format!("{call}::<_,_>"), &format!("{call}::<_,Error>"));
        let why = diagnostic(&bad);
        assert!(
            why.contains("::Error =") && why.contains("ConversionError"),
            "{why}"
        );
    }
}

#[test]
fn the_same_map_selects_infallible_encoding_and_fallible_decoding() {
    let src = format!(
        r#"{HELPERS}
        #[contractimpl] impl Codec {{
            pub fn accepts(e:Env,m:Map<u32,bool>,n:u32)->bool reads {{}} ensures {{result}} {{
                let wrong=Val::from(n);
                checked(&e,m.clone()).is_ok() && decoded(&e,&wrong,m).is_err()
            }}
        }}"#
    );
    model(&src);
    let explicit = src
        .replace("checked(&e", "checked::<_,Infallible>(&e")
        .replace("decoded(&e", "decoded::<_,ConversionError>(&e");
    assert_eq!(bytes(&src), bytes(&explicit));
    for (actual, wrong) in [
        ("Infallible", "ConversionError"),
        ("ConversionError", "Infallible"),
    ] {
        let why = diagnostic(&explicit.replace(&format!("_,{actual}>"), &format!("_,{wrong}>")));
        assert!(why.contains("::Error =") && why.contains(actual), "{why}");
    }
}

#[test]
fn a_fallible_private_codec_uses_the_actual_input_and_output_endpoints() {
    let src = format!(
        r#"{DECODE}
        fn decode<T,A,E>(e:&Env,_shape:T,n:A)->Result<T,E>
            where T:TryFromVal<Env,A,Error=E> {{ T::try_from_val(e,&n) }}
        fn encode<T,A,E>(e:&Env,_shape:T,n:A)->Result<T,E>
            where A:TryIntoVal<Env,T,Error=E> {{ n.try_into_val(e) }}
        #[contract] struct Gauge;
        #[contractimpl] impl Gauge {{
            pub fn accepts(e:Env,n:u32)->bool reads {{}} ensures {{result==(n<=100)}} {{
                decode(&e,Level(0),n).is_ok() && encode::<_,_,_>(&e,Level(0),n).is_ok()
            }}
        }}"#
    );
    model(&src);
    assert!(proof_error(&src.replace("result==(n<=100)", "result==(n<100)")).contains("ensures"));
    let why = diagnostic(&src.replace("Level(0),n", "Level(0),n as u64"));
    assert!(why.contains("does not implement"), "{why}");
}

#[test]
fn a_shared_error_must_agree_on_every_bound_in_either_order() {
    let src = r#"
        fn compatible<A,B,E>(a:A,b:B)->bool
            where A:TryIntoVal<Env,Val,Error=E>, B:TryIntoVal<Env,Val,Error=E> {true}
        #[contract]pub fn check(n:u32,b:bool)->bool ensures {result} {compatible(n,b)}
    "#;
    model(src);
    for call in ["compatible(n,b)", "compatible(b,n)"] {
        let bad = src
            .replace("b:bool", "b:u64")
            .replace("compatible(n,b)", call);
        let why = diagnostic(&bad);
        assert!(
            why.contains("conflicting values for generic parameter E"),
            "{why}"
        );
    }
    let bad = r#"
        fn same<T,E>(value:T)->T
            where T:TryIntoVal<Env,Val,Error=E>+TryFromVal<Env,Val,Error=E> {value}
        #[contract]pub fn check(m:Map<u32,bool>)->Map<u32,bool> {same(m)}
    "#;
    let why = diagnostic(bad);
    assert!(
        why.contains("conflicting values for generic parameter E"),
        "{why}"
    );
}

#[test]
fn inference_waits_for_a_known_endpoint_and_does_not_guess_the_impl() {
    // A is considered before T. Only after T=u64 supplies E=Error
    // can Val's impl with that source determine F.
    let chain = r#"
        fn linked<A,T,E,F>(a:A,t:T)->bool where
            A:TryFromVal<Env,E,Error=F>, T:TryIntoVal<Env,Val,Error=E> {true}
        #[contract]pub fn check(v:Val,n:u64)->bool {linked(v,n)}
    "#;
    let explicit = chain.replace("linked(v,n)", "linked::<_,_,Error,ConversionError>(v,n)");
    assert_eq!(bytes(chain), bytes(&explicit));
    for (params, bound, missing) in [
        ("T,A,E", "A:TryFromVal<Env,Val,Error=E>", "A"),
        ("T,A,E", "T:TryFromVal<Env,A,Error=E>", "A"),
        ("T,E", "T:TryFromVal<Env,E,Error=E>", "E"),
        ("T,E", "T:TryIntoVal<Env,Val,Error=ConversionError>", "E"),
    ] {
        let why = diagnostic(&format!(
            "fn pending<{params}>(x:T)->bool where {bound} {{true}}
             #[contract]pub fn check(n:u32)->bool {{pending(n)}}"
        ));
        assert!(
            why.contains(&format!("cannot infer {missing}")),
            "{bound}: {why}"
        );
    }
}
