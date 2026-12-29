//! Match the endpoint and direction of each SDK conversion bound at
//! specialization time, including obligations on unused arguments.
use super::*;

const METHODS: &str = r#"
    fn write<A:IntoVal<Env,B>,B>(e:&Env,a:A)->B {a.into_val(e)}
    fn read<A,B>(e:&Env,a:A)->B where B:FromVal<Env,A> {B::from_val(e,&a)}
    fn checked<A,B:TryFromVal<Env,A>>(e:&Env,a:A)->bool
        where B::Error:core::fmt::Debug {
        let out:Result<B,B::Error>=B::try_from_val(e,&a);
        out.is_ok()
    }
    fn accepted<A,B>(e:&Env,a:A)->bool
        where A:TryIntoVal<Env,B>, <A as TryIntoVal<Env,B>>::Error:core::fmt::Debug{
        let out:Result<B,A::Error>=a.try_into_val(e);
        out.is_ok()
    }
"#;

#[test]
fn both_directions_use_the_declared_non_val_endpoint() {
    let src = format!(
        r#"{DECODE}{METHODS}
        #[contract] struct Gauge;
        #[contractimpl] impl Gauge{{
            pub fn accept(e:Env,n:u32)->bool reads {{}} ensures {{result==(n<=100)}} {{
                checked::<u32,Level>(&e,n) && accepted::<u32,Level>(&e,n)
            }}
            pub fn value(e:Env,n:u32)->u32 reads {{}} requires {{n<=100}} ensures {{result==n}} {{
                let a=read::<u32,Level>(&e,n);
                let b=write::<u32,Level>(&e,n);
                assert!(a.0==b.0);
                a.0
            }}
        }}
    "#
    );
    model(&src);
    assert!(proof_error(&src.replace("result==(n<=100)", "result==(n<100)")).contains("ensures"));
}

#[test]
fn generic_private_implementations_and_const_widths_substitute_the_target() {
    let src = r#"
        struct Wrapper<T>(T);
        impl<T:Copy> IntoVal<Env,T> for Wrapper<T>{
            fn into_val(&self,_:&Env)->T{self.0}
        }
        fn open<T,U>(e:&Env,w:T)->U where T:soroban_sdk::IntoVal<Env,U> {w.into_val(e)}
        fn salt<S:IntoVal<Env,BytesN<N>>,const N:usize>(e:&Env,s:S)->BytesN<N>{
            s.into_val(e)
        }
        #[contract] struct C;
        #[contractimpl] impl C{
            pub fn example(e:Env,s:BytesN<32>,n:u32)->(BytesN<32>,u32)
                reads {} ensures {result.0==s && result.1==n}{
                (salt::<BytesN<32>,32>(&e,s),open::<Wrapper<u32>,u32>(&e,Wrapper(n)))
            }
        }"#;
    model(src);
    let wrong = src.replace("32>(&e,s)", "31>(&e,s)");
    // The expected tuple type constrains N before impl lookup.
    let conflict = diagnostic(&wrong);
    assert!(
        conflict.contains("conflicting values for generic parameter N"),
        "{conflict}"
    );
    // Discard the result so the mismatch can only be detected by the bound.
    let missing = src.replace("(salt::<", "let _ = salt::<BytesN<32>,31>(&e,s); (salt::<");
    let bound = diagnostic(&missing);
    assert!(bound.contains("IntoVal"), "{bound}");
}

#[test]
fn fallible_and_infallible_impls_cannot_supply_each_others_bounds() {
    let base = r#"
        struct Bought(u32);
        impl IntoVal<Env,u32> for Bought{
            fn into_val(&self,_:&Env)->u32{self.0}
        }
        impl TryIntoVal<Env,u64> for Bought{
            type Error=ConversionError;
            fn try_into_val(&self,_:&Env)->Result<u64,Self::Error>{Ok(self.0 as u64)}
        }
        fn keep<T:BOUND>(_arg:T)->u32 {7}
        #[contract] struct C;
        #[contractimpl] impl C{
            pub fn price(n:u32)->u32 reads {} ensures {result==7} {keep(Bought(n))}
        }"#;
    for bound in ["IntoVal<Env,u32>", "TryIntoVal<Env,u64>"] {
        model(&base.replace("BOUND", bound));
    }
    for bound in [
        "IntoVal<Env,u64>",
        "TryIntoVal<Env,u32>",
        "FromVal<Env,u32>",
        "TryFromVal<Env,u64>",
        "IntoVal<Env,Bytes>",
    ] {
        let e = diagnostic(&base.replace("BOUND", bound));
        assert!(e.contains("does not implement"), "{bound} {e}");
    }
}

#[test]
fn disambiguate_the_endpoint_with_a_qualified_projection() {
    let src = r#"
        fn choose<T>(e:&Env,n:u32)->bool
            where T:TryFromVal<Env,u32>+TryFromVal<Env,Val>,
                  <T as TryFromVal<Env,u32>>::Error:core::fmt::Debug{
            let answer:Result<T,<T as TryFromVal<Env,u32>>::Error>=T::try_from_val(e,&n);
            answer.is_ok()
        }
        #[contract] struct C;
        #[contractimpl] impl C{
            pub fn run(e:Env,n:u32)->bool reads {} ensures {result} {choose::<u32>(&e,n)}
        }"#;
    model(src);
    for projection in [
        "T::Error",
        "<T as TryFromVal<Env,u64>>::Error",
        "<T as TryIntoVal<Env,u32>>::Error",
    ] {
        let e = diagnostic(&src.replace("<T as TryFromVal<Env,u32>>::Error", projection));
        assert!(e.contains("associated error"), "{e}");
    }
}

#[test]
fn invalid_parameter_lists_and_namespaces_fail_before_specialization() {
    for bound in [
        "TryFromVal",
        "IntoVal<Env>",
        "FromVal<Val,u32>",
        "TryIntoVal<Env,u32,u32>",
        "other::IntoVal<Env,u32>",
        "IntoVal<Env,4>",
    ] {
        let e = diagnostic(&format!(
            "fn rule<T:{bound}>(){{}} #[contract]pub fn go(){{}}"
        ));
        assert!(e.contains("generic bound"), "{bound} {e}");
    }
}
#[test]
fn byte_backed_wrappers_satisfy_only_the_direct_into_bound_of_their_width() {
    let src = r#"
        use soroban_sdk::crypto::bn254::Bn254Fp;
        fn keep<S:IntoVal<Env,BytesN<32>>>(_a:S)->bool {true}
        #[contract] struct C;
        #[contractimpl] impl C{
            pub fn supported(a:Bn254Fp)->bool reads {} ensures {result} {keep(a)}
        }"#;
    model(src);
    for bound in [
        "IntoVal<Env,BytesN<31>>",
        "TryIntoVal<Env,BytesN<32>>",
        "FromVal<Env,BytesN<32>>",
    ] {
        let e = diagnostic(&src.replace("IntoVal<Env,BytesN<32>>", bound));
        assert!(e.contains("does not implement"), "{e}");
    }
}

#[test]
fn a_typed_marker_does_not_hide_bound_ambiguity_or_missing_endpoints() {
    let body = r#"
        fn keep<T:TryFromVal<Env,u32>+TryFromVal<Env,u32>>(v:T)->T
            where T::Error:core::fmt::Debug {v}
        #[contract]pub fn price(n:u32)->u32 ensures {result==n} {keep(n)}
    "#;
    model(body);
    let e = diagnostic(&body.replace("Env,u32", "Env,u64"));
    assert!(e.contains("does not implement"), "{e}");
    let e = diagnostic("type Bad<T:IntoVal<Env,Bytes>> = T; #[contract]pub fn test(){}");
    assert!(e.contains("type aliases"), "{e}");
}

#[test]
fn both_sdk_directions_keep_the_exact_error_despite_the_implied_into_bound() {
    // These are ordinary SDK helper signatures. Add the proof clause
    // separately to compare its artifact with the original guest.
    let src = r#"
        use soroban_sdk::{contract,contractimpl,ConversionError,Env,Error,TryFromVal,TryIntoVal,Val};
        fn decode<T:TryFromVal<Env,Val,Error=ConversionError>>(e:&Env,v:&Val)
            ->Result<T,ConversionError>
            where T::Error:core::fmt::Debug+Into<soroban_sdk::Error> {
            T::try_from_val(e,v)
        }
        fn encode<T:TryIntoVal<Env,Val,Error=ConversionError>>(e:&Env,t:T)
            ->Result<Val,ConversionError>
            where <T as TryIntoVal<Env,Val>>::Error:core::convert::Into<soroban_sdk::Error> {
            t.try_into_val(e)
        }
        fn rejected<T:TryFromVal<Env,Val>>(e:&Env,v:&Val)->bool
            where T::Error:Into<Error> {
            match T::try_from_val(e,v) {
                Ok(_) => false,
                Err(failure) => {
                    let normalized:Error=failure.into();
                    normalized==Error::from(ConversionError)
                }
            }
        }
        #[contract] pub struct Codec;
        #[contractimpl] impl Codec {
            pub fn round(e:Env,n:u32)->bool {
                let raw=encode(&e,n).unwrap();
                decode::<u32>(&e,&raw).unwrap()==n && decode::<bool>(&e,&raw).is_err()
                    && rejected::<bool>(&e,&raw)
            }
        }"#;
    let checked = src.replace("->bool {", "->bool ensures {result} {");
    model(&checked);
    assert!(
        proof_error(&checked.replace("ensures {result}", "ensures {!result}")).contains("ensures")
    );
    let bytes = |src: &str| compile_unverified(&contract(src)).unwrap().wasm;
    assert_eq!(bytes(src), bytes(&checked));
    // A u64 codec instead has SDK Error in both directions. Converting
    // a ConversionError to that type is legal but never an equality.
    for (from, to) in [("n:u32", "n:u64"), ("decode::<u32>", "decode::<u64>")] {
        let e = diagnostic(&src.replace(from, to));
        assert!(e.contains("::Error =") && e.contains("found Error"), "{e}");
    }
}

#[test]
fn equality_selects_the_correct_direction_even_when_the_helper_never_calls_it() {
    let src = r#"
        use core::convert::Infallible;
        use soroban_sdk::{contract,contractimpl,ConversionError,Env,Map,TryFromVal,TryIntoVal,Val};
        fn keep<T,E>(value:T)->T
            where T:TryIntoVal<Env,Val,Error=Infallible>+TryFromVal<Env,Val,Error=E>,
                <T as TryFromVal<Env,Val>>::Error:Into<soroban_sdk::Error>,
                <T as TryIntoVal<Env,Val>>::Error:Into<soroban_sdk::Error> {
            value
        }
        #[contract] pub struct C;
        #[contractimpl] impl C {
            pub fn echo(data:Map<u32,bool>)->Map<u32,bool>{
                keep::<_,ConversionError>(data)
            }
        }"#;
    compile_unverified(&contract(src)).unwrap();
    for (from, to) in [
        ("Error=Infallible", "Error=ConversionError"),
        ("keep::<_,ConversionError>", "keep::<_,Infallible>"),
        ("Error=E>", "Error=E>+TryFromVal<Env,Val,Error=Infallible>"),
    ] {
        let e = diagnostic(&src.replace(from, to));
        assert!(e.contains("::Error ="), "{e}");
    }
    let e = diagnostic(&src.replace("<T as TryFromVal<Env,Val>>::Error", "T::Error"));
    assert!(e.contains("associated error"), "{e}");
}

#[test]
fn a_checked_private_salt_supplies_its_blanket_into_val_at_the_deployer() {
    let src = r#"
        use soroban_sdk::{contract,contractimpl,Address,BytesN,ConversionError,Env,
            Error as HostError,IntoVal,TryFromVal,TryIntoVal};
        struct Salt(BytesN<32>);
        impl TryFromVal<Env,Salt> for BytesN<32> {
            type Error=ConversionError;
            fn try_from_val(_:&Env,s:&Salt)->Result<Self,Self::Error>{Ok(s.0.clone())}
        }
        fn address<S>(e:&Env,s:S)->Address
            where S:IntoVal<Env,BytesN<32>>+TryIntoVal<Env,BytesN<32>,Error=ConversionError>,
                  S::Error:Into<HostError> {
            e.deployer().with_current_contract(s).deployed_address()
        }
        #[contract] pub struct Factory;
        #[contractimpl] impl Factory {
            pub fn find(e:Env,s:BytesN<32>)->Address{address(&e,Salt(s))}
        }"#;
    let wasm = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    let plain = src
        .replace("+TryIntoVal<Env,BytesN<32>,Error=ConversionError>,", "")
        .replace("S::Error:Into<HostError>", "");
    assert_eq!(wasm(src), wasm(&plain));
    let bad = src.replace("32>,Error=ConversionError", "32>,Error=HostError");
    let e = diagnostic(&bad);
    assert!(
        e.contains("::Error =") && e.contains("ConversionError"),
        "{e}"
    );
}

#[test]
fn invalid_associated_items_and_unproved_error_conversions_fail_closed() {
    for bound in [
        "TryFromVal<Env,Val,Output=ConversionError>",
        "TryIntoVal<Env,Val,Error=ConversionError,Error=Error>",
        "IntoVal<Env,Val,Error=Error>",
        "FromVal<Env,Val,Error=Error>",
        "Borrow<u32,Error=Error>",
    ] {
        let msg = diagnostic(&format!(
            "fn bad<T:{bound}>(){{}} #[contract]pub fn ok(){{}}"
        ));
        assert!(msg.contains("generic bound"), "{bound}: {msg}");
    }
    for bound in [
        "T::Error:'static",
        "T::Error:Into",
        "T::Error:Into<Error,Val>",
        "T::Error:Into<ConversionError>",
        "T::Error:Into<U>",
        "T::Error:other::Into<Error>",
        "T::Error:Into<Error>+Clone",
        "<T as TryFromVal<Env,Val,Error=ConversionError>>::Error:Into<Error>",
    ] {
        let msg = diagnostic(&format!(
            "fn bad<T:TryFromVal<Env,Val>,U>() where {bound} {{}} #[contract]pub fn ok(){{}}"
        ));
        assert!(msg.contains("associated error"), "{bound}: {msg}");
    }
    let local = r#"#[contracterror] #[repr(u32)] enum Error {Bad=1}
        fn bad<T:TryIntoVal<Env,Val>>() where T::Error:Into<Error>{}
        #[contract]pub fn ok(){}"#;
    assert!(diagnostic(local).contains("associated error"));
    compile_unverified(&contract(
        &local.replace("Into<Error>", "Into<soroban_sdk::Error>"),
    ))
    .unwrap();
}

#[path = "inference.rs"]
mod inference;
