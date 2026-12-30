//! Private conversion code participates in both source and Wasm checks.
//! Keep explicit implementations separate from the SDK blanket impls.
#[path = "user/borrow.rs"]
mod borrow;
#[path = "user/collections.rs"]
mod collections;
#[path = "extension_methods.rs"]
mod extension_methods;
#[path = "user/generic_codecs.rs"]
mod generic_codecs;
#[path = "user/targets.rs"]
mod targets;

use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{compile_unverified, inspect_sdk_wasm};

const DECODE: &str = r#"
    impl TryFromVal<Env, u32> for Level {
        fn try_from_val(_: &Env, n: &u32) -> Result<Self, Self::Error> {
            if *n <= 100 { Ok(Self(*n)) } else { Err(ConversionError) }
        }
        type Error = ConversionError;
    }
    struct Level(u32);
"#;
const ENTRY: &str = r#"
    #[contract] struct Gauge;
    #[contractimpl] impl Gauge {
        pub fn valid(e:Env,n:u32)->bool reads {} ensures {result == (n <= 100)} {
            let checked: Result<Level, ConversionError> = n.try_into_val(&e);
            match checked { Ok(level) => level.0 == n, Err(_) => false }
        }
    }
"#;

#[test]
fn blanket_dispatch_checks_the_emitted_guest_and_preserves_a_counterexample() {
    let src = format!("{DECODE}{ENTRY}");
    model(&src);
    let bad = proof_error(&src.replacen("<= 100", "< 100", 1));
    assert!(bad.contains("ensures"), "{bad}");
    let wasm = compile_unverified(&contract(&src)).unwrap();
    let inspected = inspect_sdk_wasm(&wasm.wasm).unwrap();
    assert_eq!(inspected.functions.len(), 1);
    assert_eq!(inspected.specification.len(), 1);
}

#[test]
fn named_and_qualified_calls_share_a_private_policy_without_an_abi_type() {
    model(&format!(
        r#"{DECODE}
        impl IntoVal<Env, u32> for Level {{
            fn into_val(&self, _: &Env) -> u32 {{ self.0 }}
        }}
        #[contract] struct Gauge;
        #[contractimpl] impl Gauge {{
            pub fn read(e: Env, n:u32)->bool reads {{}} requires {{ n <= 100 }} ensures {{ result }} {{
                let a=Level::from_val(&e,&n);
                let b:Level=n.into_val(&e);
                let c=<Level as TryFromVal<Env,u32>>::try_from_val(&e,&n).unwrap();
                let d:u32=<Level as IntoVal<Env,u32>>::into_val(&a,&e);
                a.0 == n && b.0 == n && c.0 == n && d == n
            }}
        }}
    "#
    ));
}

#[test]
fn both_into_methods_may_be_explicit_and_have_independent_results() {
    model(
        r#"
        enum Reading { Raw(u32), Missing }
        impl FromVal<Env, u32> for Reading {
            fn from_val(_: &Env, n: &u32) -> Self {
                if *n == 0 { Self::Missing } else {Self::Raw(*n)}
            }
        }
        impl TryIntoVal<Env, u32> for Reading {
            type Error=ConversionError;
            fn try_into_val(&self, _: &Env)->Result<u32, Self::Error>{
                match self {Reading::Raw(v)=>Ok(*v), Reading::Missing=>Err(ConversionError)}
            }
        }
        impl IntoVal<Env, u32> for Reading {
            fn into_val(&self,_:&Env)->u32 {
                match self {Reading::Raw(v)=>*v, Reading::Missing=>0}
            }
        }
        #[contract] struct Gauge;
        #[contractimpl] impl Gauge {
            pub fn read(e:Env, n:u32)->bool reads {} ensures {result} {
                let r=Reading::from_val(&e,&n);
                let checked:Result<u32,ConversionError>=r.try_into_val(&e);
                let value:u32=r.into_val(&e);
                checked.is_ok()==(n!=0) && value==n
            }
        }
    "#,
    );
}

#[test]
fn a_nonzero_sized_sdk_error_survives_the_private_return() {
    model(
        r#"
        struct Price(u32);
        impl TryFromVal<Env,u32> for Price {
            type Error = Error;
            fn try_from_val(_: &Env, value: &u32)->Result<Self, Self::Error> {
                if *value==0 { Err(Error::from_contract_error(3)) } else { Ok(Self(*value)) }
            }
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn ok(e:Env,n:u32)->bool reads {} ensures {result} {
                match Price::try_from_val(&e,&n) {
                    Ok(p) => n!=0 && p.0==n,
                    Err(reason) => n==0 && reason.get_code()==3,
                }
            }
        }
    "#,
    );
}

#[test]
fn the_shared_quantity_source_keeps_local_types_out_of_the_public_exports() {
    let source = include_str!("../../../../examples/quantity/quantity.rt");
    let module = compile_unverified(source).unwrap();
    let info = inspect_sdk_wasm(&module.wasm).unwrap();
    assert!(info.functions.len() >= 7);
    assert_eq!(info.functions.len(), info.specification.len());
}

#[test]
fn invalid_sdk_implementations_fail_at_the_declaration() {
    let method =
        "fn try_from_val(_: &Env, raw:&Val)->Result<Self, Self::Error> { Err(ConversionError) }";
    let valid =
        format!("impl TryFromVal<Env,Val> for Level {{type Error=ConversionError; {method}}}");
    for (decl,reason) in [
        (valid.replacen("impl ", "#[contractimpl] impl ",1),"concrete private"),
        (valid.replacen("impl ", "impl<T> ",1),"concrete private"),
        (valid.replace("<Env,Val>", "<Env>"),"takes <Env, T>"),
        (valid.replace("<Env,Val>", "<Bytes,Val>"),"must be Env"),
        (valid.replace("type Error=ConversionError;",""),"needs type Error"),
        (valid.replace("type Error","type Other"),"one type Error"),
        (valid.replace("ConversionError;","ConversionError; type Error = ConversionError;"),"one type Error"),
        (valid.replace("ConversionError;","bool;"),"must convert into"),
        (valid.replace(method,""),"missing SDK method"),
        (valid.replace("fn try_from_val","fn from_val"),"concrete SDK method"),
        (valid.replace("fn try_from_val","pub fn try_from_val"),"private try_from_val"),
        (valid.replace("fn try_from_val","fn try_from_val<T>"),"concrete SDK method"),
        (valid.replace("(_: &Env, raw:&Val)","(&self, _: &Env)"),"use &self"),
        (valid.replace("for Level", "for u32"),"private local"),
        (valid.replace("raw:&Val","raw:Val"),"needs &Env"),
        (valid.replace("raw:&Val","raw:&mut Val"),"needs &Env"),
        (valid.replace("raw:&Val","raw:&u32"),"needs &Env"),
        (valid.replace("_: &Env","_: Env"),"needs &Env"),
        (valid.replace("_: &Env","_: &u32"),"needs &Env"),
        (valid.replace("Result<Self, Self::Error>","Result<u32, Self::Error>"),"needs &Env"),
        (format!("{valid} {valid}"),"conflicting SDK conversion"),
        (format!("{valid} impl FromVal<Env, Val> for Level {{ fn from_val(_: &Env,x:&Val)->Self {{ Self(1) }} }}"),"conflicting SDK conversion"),
    ] {
        let error=diagnostic(&format!("struct Level(u32);{decl} #[contract] pub fn read(){{}}"));
        assert!(error.contains(reason),"{decl}: {error}");
    }
}

#[test]
fn the_blanket_chain_is_directional_and_generated_implementations_are_private() {
    let body = "struct Level(u32); impl IntoVal<Env,Val> for Level {fn into_val(&self,e:&Env)->Val {self.0.into_val(e)}}";
    for (expr, reason) in [
        ("Val::from_val(&e,&item)", "no SDK from_val"),
        (
            "Val::try_from_val(&e,&item).unwrap()",
            "no SDK try_from_val",
        ),
        (
            "__rattle_monoDirectVal0(&e,&item)",
            "original contract method",
        ),
    ] {
        let source=format!("{body} #[contract] struct C; #[contractimpl] impl C {{pub fn call(e:Env)->Val{{let item=Level(1);{expr}}}}}");
        let error = diagnostic(&source);
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn nested_guest_fields_and_invocation_error_conversions_are_in_the_compiler_suite() {
    let source = include_str!("../../host/tests/values/wire/private_inputs.rt");
    let module = compile_unverified(source).unwrap();
    let info = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(info.functions.len(), 15);
    assert_eq!(info.specification.len(), 15);
}

const GENERIC_FIELDS: &str = r#"
    #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
    pub enum Bad { Range=7 }
    struct Limited(u32);
    impl TryFromVal<Env, Val> for Limited {
        type Error=Bad;
        fn try_from_val(e:&Env, v:&Val)->Result<Self, Self::Error> {
            match u32::try_from_val(e,v) {
                Ok(n) if n<100 => Ok(Self(n)),
                _=>Err(Bad::Range),
            }
        }
    }
    impl TryFromVal<Env, Limited> for Val {
        type Error=Error;
        fn try_from_val(e:&Env, v:&Limited)->Result<Self,Self::Error> {
            if v.0<100 { Ok(v.0.into_val(e)) } else { Err(Error::from_contract_error(7)) }
        }
    }
    #[contract] struct Gauge;
"#;

#[test]
fn bounds_are_checked_after_the_field_that_produces_each_word() {
    for expression in [
        "let r:Result<[Val;1],Error>=(Limited(n),Limited(1)).try_into_val(&e); r.is_ok()",
        "let x:Val=n.into_val(&e); let words:[Val;1]=[x]; let r:Result<(Limited, Limited),Error>=words.try_into_val(&e); r.is_ok()",
        "let t:(Limited,Limited)=(Limited(n),Limited(1)); let x:Val=t.into_val(&e); let v:(Limited,Limited)=x.into_val(&e); v.0.0==n",
        "let x:Val=n.into_val(&e); let t:Option<Limited>=Option::<Limited>::from_val(&e,&x); t.is_some()",
        "let t:Result<Limited,Bad>=Err(Bad::Range); let x:Val=t.into_val(&e); let out:Result<Limited,Bad>=x.into_val(&e); out.is_err()",
        "let t:Option<Limited>=Some(Limited(n)); e.storage().instance().set(&9u32,&t); e.storage().instance().get::<_,Option<Limited>>(&9u32).unwrap().is_some()",
        "let t=e.storage().instance().get::<_,Limited>(&9u32).unwrap_or(Limited(n)); t.0==n",
        "let t=e.storage().instance().get::<_,Limited>(&9u32).unwrap_or_else(|| Limited(n)); t.0==n",
        "let value=Limited(n); e.storage().temporary().set(&value,&value); e.storage().temporary().get::<_,Limited>(&value).is_some()",
        "let mut words=Vec::<Limited>::new(&e); words.push_back(Limited(n)); let raw:Val=words.into_val(&e); let decoded:Result<Vec<Limited>,ConversionError>=raw.try_into_val(&e); decoded.is_ok()",
        "let args=Vec::<Limited>::new(&e); let raw:Vec<Val>=args.into_val(&e); let view:Vec<Limited>=(&raw).into_val(&e); view.is_empty()",
    ] {
        let body=format!("{GENERIC_FIELDS} #[contractimpl] impl Gauge {{pub fn check(e:Env,n:u32)->bool{{{expression}}}}}");
        compile_unverified(&contract(&body)).unwrap_or_else(|e|panic!("{expression}: {e}"));
    }
    let error=diagnostic(&format!("{GENERIC_FIELDS} #[contractimpl] impl Gauge {{pub fn wrong(e:Env,n:u32)->u32{{let t:Option<Limited>=Some(Limited(n)); t.into_val(&e)}}}}"));
    assert!(error.contains("through Val"), "{error}");
}

#[test]
fn the_declared_conversion_traits_can_use_a_local_type_alias() {
    let body = r#"
        use soroban_sdk::TryFromVal as Read;
        type Input = Val;
        struct Meter(u32);
        impl Read<Env,Input> for Meter {
            type Error = ConversionError;
            fn try_from_val(e:&Env,v:&Input)->Result<Self,Self::Error> {
                Ok(Self(u32::try_from_val(e,v)?))
            }
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn read(e:Env,x:Val)->u32 {Meter::from_val(&e,&x).0}
        }
    "#;
    compile_unverified(&contract(body)).unwrap();
}

#[test]
fn no_implicit_impl_can_cross_a_missing_private_conversion() {
    let implementation = "struct Source(u32);impl FromVal<Env, Val> for Source {fn from_val(e:&Env,raw:&Val)->Self{Self(u32::from_val(e,raw))}}";
    for expression in [
        "let v:Result<Source,ConversionError>=raw.try_into_val(&e); v.is_ok()",
        "Source::try_from_val(&e,&raw).is_ok()",
        "let x=Source::from_val(&e,&raw); let encoded:Val=x.into_val(&e); encoded.is_void()",
        "let x:Option<Source>=e.storage().persistent().get(&5u32); x.is_some()",
    ] {
        let err=diagnostic(&format!("{implementation} #[contract] struct C; #[contractimpl] impl C{{pub fn f(e:Env,raw:Val)->bool{{{expression}}}}}"));
        assert!(
            err.contains("no SDK") || err.contains("local") || err.contains("private"),
            "{expression}: {err}"
        );
    }
}

#[test]
fn ignoring_an_input_does_not_drop_its_effects_or_capture_the_environment() {
    model(
        r#"
        enum Mark { Recorded }
        impl FromVal<Env,u32> for Mark {
            fn from_val(_sdk_input0:&Env,_:&u32)->Self {
                let _sdk_input1=7u32;
                Self::Recorded
            }
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn mark(e:Env)->u32 reads {} ensures {result==1} {
                let mut calls=0u32;
                let _=Mark::from_val(&e,&{calls+=1; 8u32});
                calls
            }
        }
    "#,
    );
}

#[test]
fn contract_declarations_keep_their_own_sc_error_name() {
    for declaration in [
        "#[contracttype] pub struct ScError { pub amount:u32 }",
        "#[contracttype] pub enum ScError { Sale(u32), Closed }",
    ] {
        // Resolve in declaration order independently of the function.
        let methods =
            "#[contract] struct C; #[contractimpl] impl C {pub fn echo(x:ScError)->ScError{x}}";
        let body = format!("{methods} {declaration}");
        let module = compile_unverified(&contract(&body)).unwrap();
        let info = inspect_sdk_wasm(&module.wasm).unwrap();
        assert_eq!(info.functions.len(), 1);
        assert_eq!(info.specification.len(), 2);
    }
}

#[test]
fn codec_and_sc_error_payloads_propagate_once_through_a_private_call() {
    let input = r#"
        use soroban_sdk::xdr::{self, ScError, ScErrorCode, ScErrorType};
        fn decode(limit: bool)->Result<u32,xdr::Error>{
            if limit {Err(xdr::Error::LengthLimitExceeded)} else {Ok(9)}
        }
        fn accepted(n:u32)->Result<u32,ScError>{
            if n>9 {Err(ScError::Contract(n))} else {Ok(n)}
        }
        fn read(limit:bool,n:u32)->Result<u32,Error>{
            let cap=decode(limit)?;
            let value=accepted(n)?;
            Ok(cap-value)
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn check(limit:bool,n:u32)->bool reads {} ensures {result} {
                match read(limit,n) {
                    Ok(value)=> !limit && n<=9 && value==9-n,
                    Err(err) if limit=>err.is_type(ScErrorType::Context) && err.is_code(ScErrorCode::ExceededLimit),
                    Err(err)=>n>9 && err.is_type(ScErrorType::Contract) && err.get_code()==n
                }
            }
        }
    "#;
    model(input);
    let altered = input.replace("xdr::Error::LengthLimitExceeded", "xdr::Error::Invalid");
    assert!(proof_error(&altered).contains("ensures"));
}

#[test]
fn missing_arms_take_the_complete_type_without_evaluating_later_arms() {
    model(
        r#"
        struct Digit(u32);
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn choice(n:u32)->bool reads {} ensures {result} {
                let mut calls=0u32;
                let selected=if n==0 { None } else { calls+=1; Some(Digit(n)) };
                let repeated=match n {0=>{ Option::None }, _=> Some(Digit(n))};
                let another=match n {0=>None,1=>Some(Digit(1)),_=>None};
                let ok=match selected {None=>calls==0 && n==0, Some(d)=>calls==1 && d.0==n};
                let from_core=if n==0 { core::option::Option::None } else { Some(Digit(n)) };
                let alternate=match n {0=>core::option::Option::None, _=> Some(n)};
                ok && repeated.is_some()==(n!=0) && another.is_some()==(n==1) &&
                    from_core.is_none()==(n==0) && alternate.is_some()==(n!=0)
            }
        }
    "#,
    );
    for bad in [
        // A directly returned local inherits u32 before the match is analyzed.
        "let item=match n {0=>None,_=>3u32}; item",
        // Otherwise the mismatch is discovered when the arms are joined.
        "let item=match n {0=>None,_=>3u32}; item+1",
        "let item=match n {0=>3u32,_=>Option::None}; item+1",
        "let item=if n==0 { core::option::Option::None } else { n }; item+1",
    ] {
        let error = diagnostic(&format!("#[contract] pub fn bad(n:u32)->u32{{{bad}}}"));
        assert!(error.contains("None needs an Option"), "{bad}: {error}");
    }
}

#[test]
fn every_private_input_export_infers_its_own_storage_and_conversion_types() {
    // Compiling each export alone also collects independent diagnostics
    // when a full guest would stop at the first invalid body.
    let file = syn::parse_file(include_str!(
        "../../host/tests/values/wire/private_inputs.rt"
    ))
    .unwrap();
    let contract = file
        .items
        .iter()
        .position(|item| {
            matches!(item, syn::Item::Impl(i)
        if i.attrs.iter().any(|a|a.path().is_ident("contractimpl")))
        })
        .unwrap();
    let syn::Item::Impl(declaration) = &file.items[contract] else {
        unreachable!()
    };
    let mut failures = Vec::new();
    for item in &declaration.items {
        let syn::ImplItem::Fn(method) = item else {
            unreachable!()
        };
        let mut guest = file.clone();
        let syn::Item::Impl(block) = &mut guest.items[contract] else {
            unreachable!()
        };
        block.items = vec![item.clone()];
        let source = quote::quote!(#guest).to_string();
        if let Err(reason) = compile_unverified(&source) {
            failures.push(format!("{}: {reason}", method.sig.ident));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
