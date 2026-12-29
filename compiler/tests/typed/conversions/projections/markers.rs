//! Private SDK markers are legal generic arguments without becoming wire
//! values. The Rust bounds on each marker still apply after substitution.
use crate::{contract, diagnostic, model};
use rattle_soroban::compile_unverified;

#[test]
fn sdk_error_inference_keeps_a_local_result_discriminant() {
    model(
        r#"
        fn accepted<E:core::fmt::Debug>(r:Result<u32,E>)->bool { r.is_ok() }
        #[contract] pub fn test(flag:bool,n:u32)->bool ensures {result == flag} {
            let r:Result<u32,ConversionError>=if flag { Ok(n) } else { Err(ConversionError) };
            accepted(r)
        }
    "#,
    );
}

#[test]
fn a_private_marker_can_move_through_a_record_or_a_result() {
    let source = r#"
        use core::convert::Infallible;
        use soroban_sdk::xdr;
        struct Packet<T>(T);
        fn unpack<T>(value:Packet<T>)->T { value.0 }
        fn accepted<E:core::fmt::Debug+PartialEq>(r:Result<u32,E>)->bool { r.is_ok() }
        fn ordinary<E:Eq>(v:E)->E { v }
        fn always<E:Copy+Clone+core::fmt::Debug+Eq+Ord+PartialOrd>(r:Result<u32,E>)->bool { r.is_ok() }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn check(e:Env,raw:Val,n:u32)->bool {
                let failed:Result<u32,ConversionError>=Err(ordinary(unpack(Packet(ConversionError))));
                let codec:Result<u32,xdr::Error>=Err(unpack(Packet(xdr::Error::LengthLimitExceeded)));
                let ok:Result<u32,Infallible>=Ok(n);
                !accepted(failed) && !accepted(codec) && always(ok)
                    && accepted(u32::try_from_val(&e,&raw))
            }
        }
    "#;
    compile_unverified(&contract(source)).unwrap();
}

#[test]
fn unsupported_marker_bounds_fail_even_if_the_body_ignores_the_argument() {
    for (ty, bound) in [
        ("ConversionError", "Clone"),
        ("ConversionError", "Copy"),
        ("ConversionError", "Ord"),
        ("ConversionError", "PartialOrd"),
        ("ConversionError", "Default"),
        ("ConversionError", "IntoVal<Env,Val>"),
        ("ConversionError", "TryFromVal<Env,Val>"),
        ("Infallible", "Default"),
        ("Infallible", "FromVal<Env,Val>"),
        ("xdr::Error", "Clone"),
        ("xdr::Error", "Copy"),
        ("xdr::Error", "Eq"),
        ("xdr::Error", "PartialOrd"),
        ("xdr::Error", "TryIntoVal<Env,Val>"),
        ("Packet<ConversionError>", "Clone"),
        ("Choice<xdr::Error>", "Eq"),
        ("(u32,Packet<ConversionError>)", "Ord"),
        ("Option<Packet<ConversionError>>", "Clone"),
        ("Result<Packet<ConversionError>,Error>", "Clone"),
    ] {
        let source = format!(
            r#"
            use core::convert::Infallible;
            use soroban_sdk::xdr;
            #[derive(Clone,Eq,PartialEq,Ord,PartialOrd)] struct Packet<T>(T);
            #[derive(Clone,Eq,PartialEq)] enum Choice<T> {{ Present(T), Missing }}
            fn accepts<T:{bound}>()->bool {{ true }}
            #[contract] pub fn check()->bool {{ accepts::<{ty}>() }}
        "#
        );
        let error = diagnostic(&source);
        let name = bound.split('<').next().unwrap();
        assert!(
            error.contains(&format!("does not implement {name}")),
            "{ty}: {error}"
        );
    }
}

#[test]
fn owned_failures_do_not_implement_clone_but_shared_references_do() {
    let borrowed = r#"
        fn borrow(e:&ConversionError)->bool { let _=e.clone(); true }
        #[contract] pub fn read()->bool {
            let marker=ConversionError;
            let _=(&marker).clone();
            borrow(&marker)
        }
    "#;
    compile_unverified(&contract(borrowed)).unwrap();
    for value in ["ConversionError", "xdr::Error::LengthLimitExceeded"] {
        let error = diagnostic(&format!(
            r#"
            use soroban_sdk::xdr;
            #[contract] pub fn fail() {{ let marker={value}; let _=marker.clone(); }}
        "#
        ));
        assert!(
            error.contains("does not implement Clone"),
            "{value}: {error}"
        );
    }
}

#[test]
fn private_substitution_does_not_authorize_a_public_parameter_or_storage_write() {
    for source in [
        "#[contract] pub fn fail(marker:ConversionError)->u32 {1}",
        "struct Packet<T>(T); #[contract] pub fn fail(marker:Packet<ConversionError>)->u32 {1}",
        r#"
            fn keep<T>(v:T)->T {v}
            #[contract] struct C;
            #[contractimpl] impl C {
                pub fn fail(e:Env) {
                    let marker=keep(ConversionError);
                    e.storage().instance().set(&1u32,&marker);
                }
            }
        "#,
    ] {
        let error = diagnostic(source);
        assert!(error.contains("local"), "{error}");
    }
}

#[test]
fn projected_aliases_can_follow_their_contract_fields() {
    let source = r#"
        use soroban_sdk::unwrap::UnwrapOptimized;
        #[contracttype] pub struct Entry { pub n: Count }
        #[contract] struct Test;
        #[contractimpl] impl Test {
            pub fn read(entry:Entry)->Count { entry.n }
        }
        type Count = u32;
    "#;
    let wasm = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    let expected = wasm(source);
    for definition in [
        "type Count = <Option<u32> as UnwrapOptimized>::Output;",
        "type Count = Output<u32>; type Output<T> = <Option<T> as UnwrapOptimized>::Output;",
    ] {
        assert_eq!(
            wasm(&source.replace("type Count = u32;", definition)),
            expected
        );
    }
}

#[test]
fn early_projection_preserves_alias_and_field_validation() {
    for (definition, expected) in [
        (
            "type Count = <Option<Count> as UnwrapOptimized>::Output;",
            "recursive",
        ),
        (
            "type Count = <Option<Hidden> as UnwrapOptimized>::Output; struct Hidden(u32);",
            "local",
        ),
        ("type Count = <u32 as TryFromVal<Env,Val>>::Error;", "local"),
    ] {
        let error = diagnostic(&format!(
            r#"
            use soroban_sdk::unwrap::UnwrapOptimized;
            #[contracttype] pub struct Entry {{ pub n: Count }}
            #[contract] struct Test;
            #[contractimpl] impl Test {{ pub fn run()->u32 {{ 1 }} }}
            {definition}
        "#
        ));
        assert!(error.contains(expected), "{definition}: {error}");
    }
}
