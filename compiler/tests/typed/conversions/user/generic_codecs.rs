//! A codec binds a complete local owner. Keep independent instances and
//! concrete implementations separate even when their payloads coincide.
use super::*;

const READING: &str = r#"
    struct Reading<T>(T);
    impl<T: Copy> IntoVal<Env,T> for Reading<T> {
        fn into_val(&self,_:&Env)->T { self.0 }
    }
"#;

#[test]
fn generic_private_codecs_preserve_their_arguments_and_prove_the_guest() {
    let policy = format!(
        r#"{READING}
        struct Window<const N:u32>(u32);
        impl<const N:u32> IntoVal<Env,u32> for Window<N> {{
            fn into_val(&self,_:&Env)->u32 {{ self.0.min(N) }}
        }}
        #[contract] struct C;
        #[contractimpl] impl C {{
            pub fn accept(e:Env,n:u32,flag:bool)->bool reads {{}} ensures {{ result }} {{
                let r=Reading(n);
                let f=Reading(flag);
                let word:u32=r.into_val(&e);
                let again:u32=r.into_val(&e);
                let bit:bool=f.into_val(&e);
                let a=Window::<4>(n);
                let b=Window::<7>(n);
                let cap:u32=a.into_val(&e);
                let other:u32=b.into_val(&e);
                word==n && again==word && bit==flag && cap==n.min(4) && other==n.min(7)
            }}
        }}
    "#
    );
    model(&policy);
    let bad = proof_error(&policy.replace("other==n.min(7)", "other==n.min(4)"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn a_specialized_codec_keeps_its_private_type_off_the_wire() {
    let src = r#"
        struct Case<T>(T);
        impl IntoVal<Env,u32> for Case<u32> {
            fn into_val(&self,_:&Env)->u32 {self.0}
        }
        impl IntoVal<Env,u32> for Case<bool> {
            fn into_val(&self,_:&Env)->u32 {if self.0 {1} else {0}}
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn read(e:Env,n:u32,flag:bool)->(u32,u32) {
                let a=Case(n);
                let b=Case(flag);
                let x:u32=a.into_val(&e);
                let y:u32=b.into_val(&e);
                (x,y)
            }
        }
    "#;
    let module = compile_unverified(&contract(src)).unwrap();
    assert_eq!(
        inspect_sdk_wasm(&module.wasm).unwrap().specification.len(),
        1
    );
}

#[test]
fn generic_and_concrete_codecs_cannot_overlap_in_either_order() {
    let fixed = "impl IntoVal<Env,u32> for Reading<u32> { fn into_val(&self,e:&Env)->u32{self.0} }";
    let generic = "impl<T> IntoVal<Env,u32> for Reading<T> { fn into_val(&self,e:&Env)->u32{0} }";
    for (a, b) in [(generic, generic), (fixed, generic), (generic, fixed)] {
        let err = diagnostic(&format!(
            "struct Reading<T>(T); {a} {b} #[contract]pub fn call(){{}}"
        ));
        assert!(err.contains("conflicting SDK conversion"), "{err}");
    }
}

#[test]
fn conversion_headers_must_bind_the_exact_owner_and_borrow_the_payload() {
    for owner in ["Reading", "Reading<T,T>", "Reading<bool>", "Count<T>"] {
        let err = diagnostic(&format!(
            r#"
            struct Reading<T>(T);
            struct Count<const N:u32>(u32);
            impl<T> IntoVal<Env,u32> for {owner} {{fn into_val(&self,e:&Env)->u32{{0}}}}
            #[contract]pub fn call(){{}}"#
        ));
        assert!(err.contains("bind each parameter"), "{owner} {err}");
    }
    let err = diagnostic(
        r#"
        struct Reading<T>(T);
        impl<T> FromVal<Env,(u32,u32)> for Reading<T> {
            fn from_val(e:Env,n:(u32,u32))->Self {panic!()}
        }
        #[contract]pub fn call(){}
    "#,
    );
    assert!(err.contains("shared input"), "{err}");
}

#[test]
fn the_selected_conversion_checks_input_type_return_and_error() {
    let src = r#"
        struct Width<T>(T);
        impl<T> TryFromVal<Env,Val> for Width<T> {
            type Error=ConversionError;
            fn try_from_val(e:&Env,x:&Val)->Result<Self,Self::Error>{Err(ConversionError)}
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn decode(e:Env,x:Val)->bool{Width::<u32>::try_from_val(&e,&x).is_ok()}
        }"#;
    compile_unverified(&contract(src)).unwrap();
    for (change, expected) in [
        (
            src.replace("x:&Val", "x:&u32"),
            "invalid specialized SDK conversion",
        ),
        (
            src.replace("Result<Self,Self::Error>", "Result<u32,Self::Error>"),
            "invalid specialized SDK conversion",
        ),
        (
            src.replace("type Error=ConversionError", "type Error=u32"),
            "must convert into",
        ),
        (
            src.replace(
                "type Error=ConversionError",
                "type Error=<Width<T> as TryFromVal<Env,Val>>::Error",
            ),
            "unresolved SDK conversion error",
        ),
    ] {
        let err = diagnostic(&change);
        assert!(err.contains(expected), "{expected}: {err}");
    }
}

#[test]
fn an_associated_error_is_specialized_and_the_blanket_is_directional() {
    let src = r#"
        struct Boxed<T>(T);
        impl<T:TryFromVal<Env,Val>> TryFromVal<Env,Val> for Boxed<T> {
            type Error=T::Error;
            fn try_from_val(e:&Env,v:&Val)->Result<Self,Self::Error>{
                match T::try_from_val(e,v) {Ok(x)=>Ok(Self(x)),Err(e)=>Err(e)}
            }
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn check(e:Env,v:Val)->u32{
                let q:Result<Boxed<u32>,<Boxed<u32> as TryFromVal<Env,Val>>::Error>=v.try_into_val(&e);
                match q {Ok(x)=>x.0,Err(_)=>0}
            }
        }
    "#;
    compile_unverified(&contract(src)).unwrap();
}

#[test]
fn a_private_generic_topic_needs_the_full_conversion() {
    let header = "struct TopicsRow<T>(T); impl<T:IntoVal<Env,Val>> Topics for TopicsRow<T> {}";
    let codec = r#"
        impl<T:IntoVal<Env,Val>> IntoVal<Env,Vec<Val>> for TopicsRow<T> {
            fn into_val(&self,e:&Env)->Vec<Val>{
                let p:Val=self.0.into_val(e);
                Vec::from_array(e,[p])
            }
        }"#;
    let entry = r#"
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn post(e:Env,n:u32){e.events().publish(TopicsRow(n),n);}
        }"#;
    compile_unverified(&contract(&format!("{header}{codec}{entry}"))).unwrap();
    let partial = codec
        .replace("impl<T:IntoVal<Env,Val>>", "impl")
        .replace("TopicsRow<T>", "TopicsRow<u32>");
    let err = diagnostic(&format!("{header}{partial}{entry}"));
    assert!(err.contains("needs IntoVal"), "{err}");
}

#[test]
fn overlapping_dependent_endpoints_must_not_choose_the_first_body() {
    let another = "impl<U> IntoVal<Env,u32> for Reading<U>{fn into_val(&self,e:&Env)->u32{0}}";
    let entry = r#"
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn read(e:Env,n:u32)->u32{let r=Reading(n);r.into_val(&e)}
        }"#;
    for input in [
        format!("{READING}{another}{entry}"),
        format!("{another}{READING}{entry}"),
    ] {
        let err = diagnostic(&input);
        assert!(err.contains("ambiguous"), "{err}");
    }
}

#[test]
fn forward_codec_errors_can_be_in_headers_or_aliases_and_cycles_stop() {
    let src = r#"
        struct Binary(u32);
        struct Source(u32);
        struct Top(u32);
        type Inner=<Binary as TryFromVal<Env,Val>>::Error;
        impl TryFromVal<Env,Val> for Top {
            type Error=Inner;
            fn try_from_val(e:&Env,v:&Val)->Result<Self,Self::Error>{Err(ConversionError)}
        }
        impl TryFromVal<Env,Val> for Binary {
            type Error=<Source as TryFromVal<Env,Val>>::Error;
            fn try_from_val(e:&Env,v:&Val)->Result<Self,Self::Error>{Err(ConversionError)}
        }
        impl TryFromVal<Env,Val> for Source {
            type Error=ConversionError;
            fn try_from_val(e:&Env,v:&Val)->Result<Self,Self::Error>{Err(ConversionError)}
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn verify(e:Env,v:Val)->bool{
               let r:Result<Top,ConversionError>=v.try_into_val(&e);
               r.is_err()
            }
        }"#;
    compile_unverified(&contract(src)).unwrap();
    let invalid = src.replace(
        "type Error=ConversionError;",
        "type Error=<Binary as TryFromVal<Env,Val>>::Error;",
    );
    assert!(!diagnostic(&invalid).is_empty());
}
