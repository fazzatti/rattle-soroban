//! Concrete SDK projections must select exactly the same Rust types as the
//! pinned guest implementations, including errors that share a Void word.
use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::compile_unverified;

#[path = "projections/markers.rs"]
mod markers;

const POLICY: &str = r#"
    #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
    pub enum Fault { Range = 7 }
    struct Level(u32);
    impl TryFromVal<Env,u32> for Level {
        type Error = Fault;
        fn try_from_val(_: &Env, n:&u32)->Result<Self,Self::Error> {
            if *n <= 100 { Ok(Self(*n)) } else { Err(Fault::Range) }
        }
    }
"#;

#[test]
fn private_conversion_error_is_exact_and_replayed() {
    let source = format!(
        r#"
        {POLICY}
        use soroban_sdk::TryFromVal as Read;
        #[contract] struct Gauge;
        #[contractimpl] impl Gauge {{
            pub fn valid(e:Env,n:u32)->bool reads {{}} ensures {{result == (n <= 100)}} {{
                let checked:Result<Level,<u32 as TryIntoVal<Env,Level>>::Error>=n.try_into_val(&e);
                let same:Result<Level,<Level as Read<Env,u32>>::Error>=checked;
                match same {{ Ok(level) => level.0 == n, Err(_) => false }}
            }}
        }}
    "#
    );
    model(&source);
    let bad = proof_error(&source.replacen("<= 100", "< 100", 1));
    assert!(bad.contains("ensures"), "{bad}");
    let explicit = source
        .replace("<u32 as TryIntoVal<Env,Level>>::Error", "Fault")
        .replace("<Level as Read<Env,u32>>::Error", "Fault");
    let wasm = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    assert_eq!(wasm(&source), wasm(&explicit));
}

#[test]
fn associated_outputs_preserve_nested_error_identity() {
    let source = r#"
        use soroban_sdk::unwrap::{UnwrapOptimized, UnwrapInfallible};
        use soroban_sdk::xdr::FromXdr;
        type Attempt<T> = Result<T, ConversionError>;
        type Number = Attempt<u32>;
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn read(e:Env,raw:Val,n:u32)->u32 {
                let checked:Result<u32,<u32 as TryFromVal<Env,Val>>::Error>=u32::try_from_val(&e,&raw);
                let first:<Number as UnwrapOptimized>::Output=checked.unwrap_or(n);
                let second:<Option<u32> as UnwrapOptimized>::Output=first;
                let exact:<Result<u32,<Vec<u32> as TryIntoVal<Env,Vec<Val>>>::Error> as UnwrapInfallible>::Output=second;
                let inner:<Option<Result<u32,<u32 as FromXdr>::Error>> as UnwrapOptimized>::Output=Ok(exact);
                inner.unwrap_optimized()
            }
        }
    "#;
    compile_unverified(&contract(source)).unwrap();
    let bad = diagnostic(&source.replace("u32 as TryFromVal", "u64 as TryFromVal"));
    assert!(bad.contains("Error"), "{bad}");
}

const EXTENSIONS: &str = r#"
    struct Private(u32);
    impl TryFromVal<Env,u32> for Private {
        type Error=ScError;
        fn try_from_val(_: &Env,v:&u32)->Result<Self,Self::Error>{ Ok(Self(*v)) }
    }
    impl TryIntoVal<Env,Val> for Private {
        type Error=xdr::Error;
        fn try_into_val(&self,e:&Env)->Result<Val,Self::Error>{ Ok(self.0.into_val(e)) }
    }
    impl FromXdr for Private {
        type Error=Error;
        fn from_xdr(e: &Env,b:&Bytes)->Result<Self,Self::Error>{ Ok(Self(1)) }
    }
"#;

#[test]
fn annotation_errors_follow_the_concrete_source_and_destination() {
    let mut body = String::new();
    for (i, (projection, error)) in [
        (
            "u32 as soroban_sdk::TryFromValForContractFn<Env,Val>",
            "ConversionError",
        ),
        (
            "u64 as TryFromValForCheckAuthPayload<Env,Val>",
            "soroban_sdk::Error",
        ),
        (
            "Hash<32> as TryFromValForCheckAuthPayload<Env,Val>",
            "ConversionError",
        ),
        (
            "Hash<16> as TryFromValForCheckAuthPayload<Env,Val>",
            "ConversionError",
        ),
        ("Private as FromXdr", "Error"),
        ("Private as TryFromVal<Env,u32>", "ScError"),
        ("Private as TryIntoVal<Env,Val>", "xdr::Error"),
        ("Option<Private> as TryIntoVal<Env,Val>", "xdr::Error"),
        ("Option<u64> as FromXdr", "Error"),
        ("Option<u32> as TryFromVal<Env,Val>", "ConversionError"),
        ("Option<Map<u32,bool>> as TryIntoVal<Env,Val>", "Infallible"),
        ("Map<u32,bool> as TryFromVal<Env,Val>", "ConversionError"),
        ("Vec<u32> as TryFromVal<Env,Val>", "ConversionError"),
        ("&Vec<Val> as TryIntoVal<Env,Vec<u32>>", "Infallible"),
        ("&Bytes as TryIntoVal<Env,Val>", "ConversionError"),
        ("&str as TryIntoVal<Env,Symbol>", "ConversionError"),
        ("&[u8] as TryIntoVal<Env,Bytes>", "ConversionError"),
        ("&str as TryIntoVal<Env,Val>", "Error"),
        ("[u8;4] as TryFromVal<Env,BytesN<4>>", "ConversionError"),
        ("[u8;4] as TryIntoVal<Env,Val>", "Error"),
        ("u64 as TryFromVal<Env,u64>", "ConversionError"),
        ("Fault as TryFromVal<Env,Val>", "ConversionError"),
        ("Result<u32,Fault> as TryIntoVal<Env,Val>", "Error"),
        ("(u32,bool) as TryFromVal<Env,[Val;2]>", "Error"),
        ("(u32,bool) as TryIntoVal<Env,[Val;2]>", "Error"),
        ("(u32,bool) as TryIntoVal<Env,Vec<Val>>", "ConversionError"),
        ("() as TryIntoVal<Env,Vec<Val>>", "ConversionError"),
        ("() as TryFromVal<Env,[Val;0]>", "Error"),
    ]
    .iter()
    .enumerate()
    {
        body.push_str(&format!("let p{i}:Result<u32,<{projection}>::Error>=Ok(n); let e{i}:Result<u32,{error}>=p{i};\n"));
    }
    let src = format!(
        r#"
        use soroban_sdk::xdr::FromXdr;
        use soroban_sdk::crypto::Hash;
        use core::convert::Infallible;
        {POLICY}
        {EXTENSIONS}
        #[contract] struct C;
        #[contractimpl] impl C {{
            pub fn read(n:u32)->u32 {{ {body} n }}
        }}
    "#
    );
    compile_unverified(&contract(&src)).unwrap();
}

#[test]
fn invalid_associated_types_do_not_invent_impls() {
    for (ty, why) in [
        ("<u32>::Error", "unsupported Soroban type"),
        ("<u32 as Unknown>::Error", "unsupported Soroban type"),
        ("<u32 as TryFromVal>::Error", "qualify TryFromVal"),
        ("<u32 as TryFromVal<Env>>::Error", "qualify TryFromVal"),
        ("<u32 as TryIntoVal<bool,Val>>::Error", "must be Env"),
        ("<u32 as FromXdr<Env>>::Error", "takes no type arguments"),
        ("<u32 as TryFromVal<Env,Val>>::Output", "TryFromVal::Error"),
        ("<u32 as UnwrapOptimized>::Output", "no SDK implementation"),
        (
            "<Vec<u32> as UnwrapOptimized>::Output",
            "no SDK implementation",
        ),
        (
            "<Option<u32> as UnwrapInfallible>::Output",
            "requires Result",
        ),
        (
            "<Result<u32,ConversionError> as UnwrapInfallible>::Output",
            "requires Result",
        ),
        (
            "<u8 as TryFromVal<Env,Val>>::Error",
            "no SDK implementation",
        ),
        (
            "<Address as TryFromVal<Env,Address>>::Error",
            "no SDK implementation",
        ),
        (
            "<BytesN<4> as TryFromVal<Env,BytesN<8>>>::Error",
            "no SDK implementation",
        ),
        (
            "<Val as TryFromVal<Env,&[u8;4]>>::Error",
            "no SDK implementation",
        ),
        ("<Val as TryFromVal<Env,&mut u32>>::Error", "shared SDK"),
        (
            "<Vec<u32> as TryFromVal<Env,Vec<Val>>>::Error",
            "no SDK implementation",
        ),
        (
            "<Val as TryFromVal<Env,Private>>::Error",
            "no SDK implementation",
        ),
        (
            "<Private as TryFromValForContractFn<Env,Val>>::Error",
            "no SDK implementation",
        ),
        (
            "<Option<Private> as TryFromVal<Env,Val>>::Error",
            "no SDK implementation",
        ),
        (
            "<Val as TryFromVal<Env,Result<Private,Error>>>::Error",
            "no SDK implementation",
        ),
    ] {
        let text = format!(
            r#"
            use soroban_sdk::xdr::FromXdr;
            {EXTENSIONS}
            #[contract] struct C;
            #[contractimpl] impl C {{
                pub fn invalid(n:u32)->u32 {{ let a:Result<u32,{ty}>=Ok(n); n }}
            }}
        "#
        );
        let error = diagnostic(&text);
        assert!(error.contains(why), "{ty}: {error}");
    }
}

#[test]
fn local_traits_and_error_names_keep_their_own_identity() {
    let src = r#"
        #[contracterror] #[repr(u32)] enum Error { Bad=1 }
        struct Local(u32);
        trait FromXdr { type Error; }
        impl FromXdr for Local { type Error=u32; }
        #[contract] pub fn pass(n:u32)->u32 {
            let a:<Local as FromXdr>::Error=n;
            let b:Result<u32,<u64 as TryFromVal<Env,Val>>::Error>=Ok(a);
            let c:Result<u32,soroban_sdk::Error>=b;
            c.unwrap()
        }
    "#;
    compile_unverified(&contract(src)).unwrap();
}

#[test]
fn forward_aliases_and_private_signatures_keep_custom_errors() {
    let src = format!(
        r#"
        type Count = <Reply as UnwrapOptimized>::Output;
        type Failure = <u32 as TryIntoVal<Env,Level>>::Error;
        type Reply = Result<u32,<Level as TryFromVal<Env,u32>>::Error>;
        fn check(n:Count)->Result<u32,<u32 as TryIntoVal<Env,Level>>::Error> {{
            if n == 0 {{ Err(Fault::Range) }} else {{ Ok(n) }}
        }}
        fn apply(v:Result<u32,<Level as TryFromVal<Env,u32>>::Error>)->Count {{
            match v {{ Ok(n)=>n, Err(reason)=>fallback(reason) }}
        }}
        fn fallback(reason:Failure)-><Option<u32> as UnwrapOptimized>::Output {{
            match reason {{ Fault::Range => 9 }}
        }}
        #[contract] struct C;
        #[contractimpl] impl C {{
            pub fn read(n:u32)->u32 {{
                let checked:Reply=check(n);
                apply(checked)
            }}
        }}
        {POLICY}
    "#
    );
    compile_unverified(&contract(&src)).unwrap();
    let bad = diagnostic(&src.replace("reason:Failure", "reason:<u32 as FromXdr>::Error"));
    assert!(bad.contains("Error") || bad.contains("Fault"), "{bad}");
}

#[test]
fn generics_project_after_specialization_in_direct_and_borrowed_calls() {
    let source = r#"
        fn checked<T:TryFromVal<Env,Val>>(value:T)->Result<T,<T as TryFromVal<Env,Val>>::Error> {
            Ok(value)
        }
        fn write<T:Copy+TryFromVal<Env,Val>>(slot:&mut T, value:T)
            ->Result<T,<T as TryFromVal<Env,Val>>::Error> {
            *slot=value;
            Ok(*slot)
        }
        #[contract] pub fn read(n:u32)->u32 ensures {result == n} {
            let first:Result<u32,ConversionError>=checked(n);
            let mut slot=0u32;
            let second:Result<u32,ConversionError>=write(&mut slot, first.unwrap());
            second.unwrap()
        }
    "#;
    model(source);
}

#[test]
fn handwritten_projection_substitutes_the_impl_parameters_and_checks_bounds() {
    let source = r#"
        use soroban_sdk::unwrap::UnwrapInfallible;
        struct Packet<T>(T);
        impl<X:Copy> UnwrapInfallible for Packet<X> {
            type Output=X;
            fn unwrap_infallible(self)->Self::Output { self.0 }
        }
        struct Fixed<const N:usize>([u8;N]);
        impl<const M:usize> UnwrapInfallible for Fixed<M> {
            type Output=[u8;M];
            fn unwrap_infallible(self)->Self::Output { self.0 }
        }
        type Count=<Packet<u32> as UnwrapInfallible>::Output;
        #[contract] pub fn read(n:u32)->u32 {
            let output:Count=n;
            let bytes:<Fixed<2> as UnwrapInfallible>::Output=[1u8,2u8];
            output
        }
    "#;
    compile_unverified(&contract(source)).unwrap();
    let bad = diagnostic(&source.replace("Packet<u32>", "Packet<Bytes>"));
    assert!(bad.contains("does not implement Copy"), "{bad}");
}

#[test]
fn invalid_projection_declarations_fail_before_lowering_a_body() {
    for (declaration, why) in [
        ("type No = <Address as TryFromVal<Env,Address>>::Error;", "no SDK implementation"),
        ("type A = <Option<B> as UnwrapOptimized>::Output; type B = <Option<A> as UnwrapOptimized>::Output;", "recursive"),
        ("fn bad(n:<u32 as TryFromVal<bool,Val>>::Error)->u32{0}", "must be Env"),
        ("fn bad()-><Option<u32> as UnwrapInfallible>::Output{0}", "requires Result"),
    ] {
        let error = diagnostic(&format!("{declaration} #[contract] pub fn ok()->u32{{1}}"));
        assert!(error.contains(why), "{declaration}: {error}");
    }
}

#[test]
fn sdk_bound_shorthand_and_parameterized_aliases_preserve_exact_errors() {
    let source = r#"
        type Decoded<T>=Result<T,<T as TryFromVal<Env,Val>>::Error>;
        type Reply<T>=Decoded<T>;
        type Count=Reply<u32>;
        fn from<T:TryFromVal<Env,Val>>(value:T)->Result<T,T::Error>{ Ok(value) }
        fn into<T:TryIntoVal<Env,Val>>(value:T)->Result<T,T::Error>{ Ok(value) }
        fn xdr<T:FromXdr>(value:T)->Result<T,T::Error>{ Ok(value) }
        fn read_count(v:Reply<u32>)->u32 { v.unwrap() }
        #[contract] pub fn read(n:u32,m:u64)->u32 {
            let a:Count=from(n);
            let b:Decoded<u64>=into(m);
            let c:Result<u64,Error>=xdr(b.unwrap());
            read_count(a)
        }
    "#;
    compile_unverified(&contract(source)).unwrap();
    let ambiguous = source.replace(
        "from<T:TryFromVal<Env,Val>>",
        "from<T:TryFromVal<Env,Val>+TryIntoVal<Env,Val>>",
    );
    let bad = diagnostic(&ambiguous);
    assert!(bad.contains("Error"), "{bad}");
    let explicit = ambiguous.replacen("T::Error", "<T as TryFromVal<Env,Val>>::Error", 1);
    compile_unverified(&contract(&explicit)).unwrap();
}

#[test]
fn projection_aliases_are_available_when_registering_a_private_conversion() {
    let source = r#"
        type Marker = <u32 as TryFromVal<Env,Val>>::Error;
        struct Item(u32);
        impl TryFromVal<Env,u32> for Item {
            type Error=Marker;
            fn try_from_val(_: &Env, value:&u32)->Result<Self,Self::Error>{ Ok(Self(*value)) }
        }
        type Output = <Item as TryFromVal<Env,u32>>::Error;
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn read(e:Env,n:u32)->u32 {
                let item:Result<Item,Output>=n.try_into_val(&e);
                item.unwrap().0
            }
        }
    "#;
    compile_unverified(&contract(source)).unwrap();
}

#[test]
fn projected_aliases_reject_recursion_missing_impls_and_wrong_arity() {
    for (alias, reason) in [
        (
            "type Loop<T>=<Option<Loop<T>> as UnwrapOptimized>::Output; type Bad=Loop<u32>;",
            "recursive",
        ),
        (
            "type Fault<T>=<T as TryFromVal<Env,Val>>::Error; type Bad=Fault<u8>;",
            "no SDK implementation",
        ),
        (
            "type Fault<T>=<T as TryFromVal<Env,Val>>::Error; type Bad=Fault<u32,bool>;",
            "generic arguments",
        ),
    ] {
        let error = diagnostic(&format!("{alias} #[contract] pub fn read()->u32{{1}}"));
        assert!(error.contains(reason), "{alias}: {error}");
    }
}

#[test]
fn handwritten_xdr_can_delegate_its_error_but_cannot_project_itself() {
    let src = r#"
        use soroban_sdk::xdr::FromXdr;
        struct Count(u64);
        impl FromXdr for Count {
            type Error=<u64 as TryFromVal<Env,Val>>::Error;
            fn from_xdr(e:&Env,v:&Bytes)->Result<Self,Self::Error> {
                match u64::from_xdr(e,v) { Ok(n)=>Ok(Self(n)), Err(err)=>Err(err) }
            }
        }
        type Failure=<Count as FromXdr>::Error;
        fn code(error:Failure)->u32 { error.get_code() }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn read(n:u32)->u32 { code(Error::from_contract_error(n)) }
        }
    "#;
    compile_unverified(&contract(src)).unwrap();
    let recursive = src.replace("u64 as TryFromVal<Env,Val>", "Count as FromXdr");
    let error = diagnostic(&recursive);
    assert!(error.contains("recursive"), "{error}");
}

#[test]
fn sdk_value_bounds_are_directional_even_when_a_helper_ignores_its_type() {
    let codecs = r#"
        struct Read(u32);
        impl FromVal<Env,Val> for Read {
            fn from_val(e:&Env,v:&Val)->Self { Self(u32::from_val(e,v)) }
        }
        struct Write(u32);
        impl IntoVal<Env,Val> for Write {
            fn into_val(&self,e:&Env)->Val { self.0.into_val(e) }
        }
        struct Attempt(u32);
        impl TryIntoVal<Env,Val> for Attempt {
            type Error=ConversionError;
            fn try_into_val(&self,e:&Env)->Result<Val,Self::Error>{Ok(self.0.into_val(e))}
        }
    "#;
    for (bound, good, bad) in [
        ("IntoVal", "Write", "Attempt"),
        ("FromVal", "Read", "Write"),
        ("TryIntoVal", "Attempt", "Write"),
        ("TryFromVal", "u64", "Read"),
        ("IntoVal", "Option<Attempt>", "Option<Write>"),
        ("IntoVal", "(Attempt,u32)", "Result<Attempt,Error>"),
        ("TryFromVal", "Result<u32,Error>", "u8"),
    ] {
        let make = |ty: &str| {
            format!(
                r#"
            {codecs}
            fn accepts<T:{bound}<Env,Val>>()->bool {{ true }}
            #[contract] pub fn run()->bool {{ accepts::<{ty}>() }}
        "#
            )
        };
        compile_unverified(&contract(&make(good))).unwrap();
        let error = diagnostic(&make(bad));
        assert!(
            error.contains(&format!("does not implement {bound}")),
            "{bad}: {error}"
        );
    }
}

#[test]
fn nested_private_packets_discharge_both_blankets_only_for_a_valid_payload() {
    let source = r#"
        struct Packet<T>(T);
        impl<T:IntoVal<Env,Val>> TryFromVal<Env,Packet<T>> for Val {
            type Error=ConversionError;
            fn try_from_val(e:&Env,p:&Packet<T>)->Result<Val,Self::Error>{Ok(p.0.into_val(e))}
        }
        impl<T:TryFromVal<Env,Val>> TryFromVal<Env,Val> for Packet<T> {
            type Error=T::Error;
            fn try_from_val(e:&Env,v:&Val)->Result<Self,Self::Error>{
                match T::try_from_val(e,v) {Ok(x)=>Ok(Self(x)),Err(error)=>Err(error)}
            }
        }
        fn accepts<T:IntoVal<Env,Val>+FromVal<Env,Val>+TryIntoVal<Env,Val>+TryFromVal<Env,Val>>()->bool {true}
        #[contract] pub fn run()->bool { accepts::<Packet<Packet<u32>>>() && accepts::<[u8;4]>() }
    "#;
    compile_unverified(&contract(source)).unwrap();
    let err = diagnostic(&source.replace("Packet<Packet<u32>>", "Packet<Packet<u8>>"));
    assert!(err.contains("does not implement"), "{err}");
}

#[test]
fn a_handwritten_argument_marker_does_not_hide_sdk_tuple_and_vector_impls() {
    let source = r#"
        struct Row(u32);
        impl IntoVal<Env,Vec<Val>> for Row {
            fn into_val(&self,e:&Env)->Vec<Val>{vec![e,self.0.into_val(e)]}
        }
        impl Topics for Row {}
        impl ConstructorArgs for Row {}
        fn accepts<T:Topics+ConstructorArgs>()->bool { true }
        #[contract] pub fn run()->bool {
            accepts::<Row>() && accepts::<()>() && accepts::<Vec<u32>>() && accepts::<(u32,bool)>()
        }
    "#;
    compile_unverified(&contract(source)).unwrap();
    let error = diagnostic(&source.replace("(u32,bool)", "(Row,bool)"));
    assert!(error.contains("does not implement"), "{error}");
}

#[test]
fn private_unwrap_bounds_keep_the_tag_and_output_with_both_call_forms() {
    let source = r#"
        fn sure<T:UnwrapInfallible<Output=u32>>(arg:T)->T::Output {arg.unwrap_infallible()}
        fn read<T:UnwrapOptimized>(arg:T)->T::Output {arg.unwrap_optimized()}
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn pick(n:u32)->(u32,u32,u32,u32){
                let first:Result<u32,Infallible>=Ok(n);
                let second:Result<u32,Infallible>=Ok(n);
                let third:Result<u32,ConversionError>=Ok(n);
                (sure(first),sure::<Result<u32,Infallible>>(second),read(Some(n)),read(third))
            }
        }"#;
    compile_unverified(&contract(source)).unwrap();
    let err = diagnostic(&source.replace("sure(first)", "sure(Some(n))"));
    assert!(err.contains("UnwrapInfallible"), "{err}");
}

#[test]
fn xdr_bounds_check_the_codec_and_retain_its_specific_error() {
    let source = r#"
        struct Item(u32);
        impl FromXdr for Item {
            type Error=u32;
            fn from_xdr(e:&Env,b:&Bytes)->Result<Self,Self::Error>{Err(9)}
        }
        fn encode<T:ToXdr>(e:&Env,x:T)->Bytes{x.to_xdr(e)}
        fn decode<T:FromXdr>(e:&Env,b:&Bytes)->Result<T,T::Error>{T::from_xdr(e,b)}
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn run(e:Env,n:u32)->(u32,bool){
                let raw=encode(&e,n);
                let a=decode::<u32>(&e,&raw);
                let b=decode::<Item>(&e,&raw);
                (a.unwrap(),b.is_err())
            }
        }"#;
    compile_unverified(&contract(source)).unwrap();
    let err = diagnostic(&source.replace("encode(&e,n)", "encode(&e,Item(n))"));
    assert!(err.contains("ToXdr"), "{err}");
}
