//! The SDK collection is a host object. Its elements are private until
//! encoded, and a bad element is observable only when a typed read needs it.
use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{compile_unverified, inspect_sdk_wasm};

const ITEM: &str = r#"
    #[derive(Clone)]
    struct Tier(u32);
    impl IntoVal<Env,Val> for Tier {
        fn into_val(&self, e:&Env)->Val { self.0.into_val(e) }
    }
    impl TryFromVal<Env,Val> for Tier {
        type Error=Error;
        fn try_from_val(e:&Env,raw:&Val)->Result<Self,Self::Error> {
            match u32::try_from_val(e,raw) {
                Ok(n) if n<=100 => Ok(Self(n)),
                _ => Err(Error::from_contract_error(7)),
            }
        }
    }
"#;

fn guest(body: &str) -> String {
    format!("{ITEM} #[contract] struct C; #[contractimpl] impl C {{ {body} }}")
}

const GENERIC_CODECS: &str = include_str!("../../../host/tests/values/wire/generic_codecs.rt");

fn generic_declarations() -> &'static str {
    GENERIC_CODECS
        .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
        .unwrap()
        .split_once("#[contract]")
        .unwrap()
        .0
}

#[test]
fn generic_collections_and_codecs_remain_private_at_the_public_boundary() {
    let module = compile_unverified(GENERIC_CODECS).unwrap();
    let sdk = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(sdk.functions["markers"], 1);
    assert!(!sdk.functions.contains_key("take_packet"));
    assert_eq!(sdk.functions.len(), 6);
    assert_eq!(sdk.specification.len(), 7);
    let plain = GENERIC_CODECS.replace("<Option<u32> as UnwrapOptimized>::Output", "u32");
    assert_eq!(
        sdk.specification,
        inspect_sdk_wasm(&compile_unverified(&plain).unwrap().wasm)
            .unwrap()
            .specification
    );
    for (ty, reason) in [
        ("Vec<Packet<u32>>", "generic record Packet is local"),
        ("Map<u32,Bucket<u32>>", "generic enum Bucket is local"),
    ] {
        let message = diagnostic(&format!(
            "{} #[contract]struct C; #[contractimpl]impl C{{
                pub fn expose(value:{ty})->u32{{value.len()}}
            }}",
            generic_declarations()
        ));
        assert!(message.contains(reason), "{message}");
    }
    // A field implementing the conversion does not give its enclosing
    // type an encoder. Keep this true even when the layout is identical.
    let message = diagnostic(&format!(
        "{} struct Plain<T>(T); #[contract]struct C; #[contractimpl]impl C{{
            pub fn invalid(e:Env){{ let _=Vec::<Plain<Packet<u32>>>::new(&e); }}
        }}",
        generic_declarations()
    ));
    assert!(
        message.contains("generic record Plain is local"),
        "{message}"
    );
}

#[test]
fn emitted_vec_decodes_a_private_specialization_and_preserves_the_element() {
    let src = format!(
        r#"{}
            #[contract]struct C;
            #[contractimpl]impl C {{
                pub fn read(e:Env,n:u32)->u32 reads {{}} ensures {{result==n}} {{
                    let row=Vec::<Packet<u32>>::from_array(&e,[Packet(n)]);
                    let first=row.get_unchecked(0);
                    first.0
                }}
            }}"#,
        generic_declarations()
    );
    model(&src);
    let error = proof_error(&src.replace("[Packet(n)]", "[Packet(n ^ 1u32)]"));
    assert!(error.contains("ensures"), "{error}");
}

const U32_CODEC: &str = r#"
    struct Item<T>(T);
    impl TryFromVal<Env, Item<u32>> for Val {
        type Error=ConversionError;
        fn try_from_val(e:&Env,v:&Item<u32>)->Result<Self,Self::Error> {
            Ok(v.0.into_val(e))
        }
    }
    impl TryFromVal<Env, Val> for Item<u32> {
        type Error=ConversionError;
        fn try_from_val(e:&Env,v:&Val)->Result<Self,Self::Error> {
            Ok(Self(u32::try_from_val(e,v)?))
        }
    }
"#;

#[test]
fn a_concrete_codec_never_grants_wire_access_to_other_instantiations() {
    let source = |body: &str| {
        format!(
            r#"{U32_CODEC} #[contract]struct C;
            #[contractimpl]impl C{{pub fn run(e:Env){{{body}}}}}"#
        )
    };
    compile_unverified(&contract(&source(
        "let v=Vec::<Item<u32>>::from_array(&e,[Item(7u32)]); let _=v.get(0);",
    )))
    .unwrap();
    for body in [
        "let _=Vec::<Item<bool>>::new(&e);",
        "let _=Map::<Item<bool>,Item<u32>>::new(&e);",
        "let _=Map::<u32,(Item<u32>,Item<bool>)>::new(&e);",
        "e.storage().instance().set(&1u32,&Item(true));",
        "let _=e.storage().instance().get::<_,Item<bool>>(&1u32);",
        "let s=e.storage().instance();s.set(&Item(0u32),&1u32);s.set(&Item(true),&2u32);",
    ] {
        let error = diagnostic(&source(body));
        assert!(
            error.contains("generic record Item is local") || error.contains("needs TryIntoVal"),
            "{body}: {error}"
        );
    }
}

#[test]
fn a_generic_xdr_impl_cannot_overlap_any_applicable_val_blanket() {
    for (owner, types) in [
        ("Packet", generic_declarations()),
        ("Bucket", generic_declarations()),
        ("Item", U32_CODEC),
    ] {
        for (tr, method) in [
            ("ToXdr", "fn to_xdr(self,e:&Env)->Bytes{Bytes::new(e)}"),
            (
                "FromXdr",
                "type Error=u32;fn from_xdr(_e:&Env,_b:&Bytes)->Result<Self,Self::Error>{Err(0)}",
            ),
        ] {
            let diagnostic = diagnostic(&format!(
                "{types} impl<T> {tr} for {owner}<T>{{{method}}}
                 #[contract]struct C; #[contractimpl]impl C{{pub fn run(){{}}}}"
            ));
            assert!(
                diagnostic.contains(&format!("conflicting SDK implementation of {tr}")),
                "{owner}: {diagnostic}"
            );
        }
    }
}

#[test]
fn checked_lookup_lifts_the_success_only_and_keeps_the_decoder_error() {
    let source = guest(
        r#"
        pub fn read(e:Env,n:u32)->bool reads {} ensures {result} {
            let row=Vec::<Tier>::from_array(&e,[Tier(n)]);
            let missing=row.try_get(1).unwrap().is_none();
            let here:Result<Option<Tier>,Error>=row.try_get(0);
            let correct=match here {
                Ok(Some(t))=>n<=100 && t.0==n,
                Ok(None)=>false,
                Err(err)=>n>100 && err.get_code()==7,
            };
            missing && correct
        }
    "#,
    );
    model(&source);
    let error = proof_error(&source.replacen("n<=100", "n<100", 1));
    assert!(error.contains("ensures"), "{error}");
}

#[test]
fn set_evaluates_both_operands_before_encoding_and_a_bad_key_skips_the_value() {
    let source = r#"
        #[derive(Clone)]
        struct Mark(u32);
        impl IntoVal<Env,Val> for Mark {
            fn into_val(&self,e:&Env)->Val {
                let s=e.storage().instance();
                let before=s.get::<_,u32>(&1u32).unwrap();
                if self.0==1 { assert!(before==7); } else { assert!(before==1); }
                s.set(&1u32,&self.0);
                self.0.into_val(e)
            }
        }
        impl TryFromVal<Env,Val> for Mark {
            type Error=ConversionError;
            fn try_from_val(e:&Env,_:&Val)->Result<Self,Self::Error> {
                let s=e.storage().instance();
                assert!(s.get::<_,u32>(&1u32).unwrap()==2);
                s.set(&1u32,&3u32);
                Err(ConversionError)
            }
        }
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn trace(e:Env)->u32
            reads {instance[1u32]} modifies {instance[1u32]} ensures {result==3}
            {
                let s=e.storage().instance();
                s.set(&1u32,&0u32);
                let mut m=Map::<Mark,Mark>::new(&e);
                m.set(Mark(1),{ s.set(&1u32,&7u32); Mark(2) });
                #[bounded(1)] for entry in m.try_iter() {
                    assert!(entry.is_err());
                }
                s.get::<_,u32>(&1u32).unwrap()
            }
        }
    "#;
    model(source);
}

#[test]
fn literals_slices_extension_and_cursors_keep_their_logical_types() {
    let source = guest(
        r#"
        pub fn cursor(e:Env,n:u32)->u32 {
            let fixed=[Tier(n),Tier(3)];
            let mut a=Vec::<Tier>::new(&e);
            a.extend_from_array(fixed);
            a.extend_from_slice(&[Tier(4)]);
            a.extend([Tier(5)]);
            let b=Vec::from_iter(&e,[Tier(6),Tier(7)]);
            a.append(&b);
            let mut cursor=a.try_iter();
            let mut other=cursor.clone();
            let x:Result<Tier,Error>=cursor.next().unwrap();
            let y:Result<Tier,Error>=other.next_back().unwrap();
            x.unwrap_or(Tier(0)).0 + y.unwrap().0
        }
        pub fn pop(e:Env)->u32 {
            let mut a=Vec::from_slice(&e,&[Tier(1),Tier(2)]);
            let first=a.first().unwrap().0+a.first_unchecked().0;
            let last=a.last().unwrap().0+a.last_unchecked().0;
            first + last + a.try_pop_front().unwrap().unwrap().0 + a.pop_back().unwrap().0
        }
        pub fn named(e:Env,n:u32)->u32 {
            let data=[Tier(n),Tier(4)];
            let rows=Vec::from_iter(&e,data);
            let mut m=Map::new(&e);
            m.set(Tier(2),rows.get_unchecked(1));
            let k=m.keys().first().unwrap();
            let v=m.get(k).unwrap();
            v.0
        }
    "#,
    );
    let wasm = compile_unverified(&contract(&source)).unwrap().wasm;
    let sdk = inspect_sdk_wasm(&wasm).unwrap();
    assert_eq!(sdk.functions.len(), 3);
    assert_eq!(sdk.specification.len(), 3);
}

#[test]
fn plain_enums_and_each_map_coordinate_use_their_own_decoder() {
    let source = guest(
        r#"
        pub fn read(e:Env)->u32 {
            let a=Map::from_array(&e,[(1u32,Status::Ready)]);
            let b=Map::from_array(&e,[(Status::Ready,2u32)]);
            let mut n=0u32;
            for (k, value) in a.iter() {
                if let Status::Ready=value { n+=k; }
            }
            for item in b.try_iter() {
                let entry:Result<(Status,u32),ConversionError>=item;
                if let Ok((status,v))=entry {
                    if let Status::Ready=status { n+=v; }
                }
            }
            n
        }
    "#,
    );
    let status = r#"
        #[derive(Clone)]
        enum Status { Ready, Empty }
        impl IntoVal<Env,Val> for Status {
            fn into_val(&self,e:&Env)->Val {
                match self { Status::Ready=>true.into_val(e), Status::Empty=>false.into_val(e) }
            }
        }
        impl TryFromVal<Env,Val> for Status {
            type Error=ConversionError;
            fn try_from_val(e:&Env,raw:&Val)->Result<Self,Self::Error> {
                match bool::try_from_val(e,raw) {
                    Ok(true)=>Ok(Self::Ready),
                    Ok(false)=>Ok(Self::Empty),
                    Err(_)=>Err(ConversionError)
                }
            }
        }
    "#;
    compile_unverified(&contract(&format!("{status}{source}"))).unwrap();
}

#[test]
fn both_directions_are_required_and_no_local_item_is_an_abi_member() {
    let (encode, decode) = ITEM.split_once("impl TryFromVal").unwrap();
    let decode = format!("struct Tier(u32);impl TryFromVal{decode}");
    for implementation in [encode, &decode] {
        let source = format!(
            "{implementation} #[contract] struct C; #[contractimpl] impl C {{
            pub fn empty(e:Env) {{ let _=Vec::<Tier>::new(&e); }}
        }}"
        );
        let error = diagnostic(&source);
        assert!(error.contains("needs IntoVal and TryFromVal"), "{error}");
    }
    for body in [
        "pub fn invalid(e:Env)->Vec<Tier>{Vec::new(&e)}",
        "pub fn invalid(m:Map<u32,Tier>)->u32{m.len()}",
        "pub fn invalid(m:Map<Tier,u32>)->u32{m.len()}",
    ] {
        let error = diagnostic(&guest(body));
        assert!(error.contains("plain Rust struct Tier is local"), "{error}");
    }
    for body in [
        "let mut v=Vec::<Tier>::new(&e);v.push_back(4u32);",
        "let mut m=Map::<Tier,u32>::new(&e);m.set(4u32,1u32);",
        "let m=Map::<Tier,Tier>::new(&e);let _=m.get(1u32);",
        "let a=[2u32];let _=Vec::<Tier>::from_array(&e,a);",
    ] {
        let error = diagnostic(&guest(&format!("pub fn invalid(e:Env){{{body}}}")));
        assert!(error.contains("expected"), "{body}: {error}");
    }
}

#[test]
fn nested_encoders_require_the_exact_sdk_trait_on_each_child() {
    let field_only = ITEM.replace(
        "impl IntoVal<Env,Val> for Tier {\n        fn into_val(&self, e:&Env)->Val { self.0.into_val(e) }",
        "impl TryIntoVal<Env,Val> for Tier {
            type Error=ConversionError;
            fn try_into_val(&self,e:&Env)->Result<Val,Self::Error>{ Ok(self.0.into_val(e)) }"
    );
    let valid = r#"
        pub fn fields(e:Env,n:u32)->(Val,Val) {
            let options=Vec::from_array(&e,[Some(Tier(n))]);
            let pairs=Map::from_array(&e,[(1u32,(Tier(n),2u32))]);
            (options.to_val(),pairs.to_val())
        }
    "#;
    let source = guest(valid);
    let error = diagnostic(&source);
    assert!(error.contains("needs TryIntoVal"), "{error}");
    compile_unverified(&contract(&source.replace(ITEM, &field_only))).unwrap();
    for (ty, expected) in [
        ("Vec<Tier>", "needs IntoVal"),
        ("Map<u32,Tier>", "needs IntoVal"),
        ("Result<Tier,Error>", "needs Val: TryFromVal"),
        ("(Tier,u8)", "local Rust values"),
    ] {
        let source = guest(&format!(
            "pub fn invalid(e:Env){{let _=Vec::<{ty}>::new(&e);}}"
        ));
        let error = diagnostic(&source.replace(ITEM, &field_only));
        assert!(error.contains(expected), "{ty}: {error}");
    }
    let error = diagnostic(&guest(
        r#"
        pub fn invalid(e:Env) {
            let unsupported:Result<Tier,ConversionError>=Err(ConversionError);
            let _=Vec::from_array(&e,[unsupported]);
        }
    "#,
    ));
    assert!(error.contains("Result needs a contract error"), "{error}");
}
