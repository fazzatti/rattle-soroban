//! Handwritten SDK extension traits call ordinary Rust bodies. They do
//! not add event or private type entries to the public contract spec.
use super::*;

const SOURCE: &str = include_str!("../../host/tests/values/wire/extension_methods.rs");

#[test]
fn guest_methods_keep_the_public_surface_and_private_representation_separate() {
    let module = compile_unverified(SOURCE).unwrap();
    let info = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(info.functions.len(), 4);
    assert_eq!(info.specification.len(), 4);
}

const CODECS: &str = r#"
    use soroban_sdk::xdr::{FromXdr,ToXdr};
    struct Digit(u32);
    impl FromXdr for Digit {
        type Error = u32;
        fn from_xdr(_e:&Env,b:&Bytes)->Result<Self,Self::Error> {
            if b.len()==1 {Ok(Self(8))} else {Err(9)}
        }
    }
    impl ToXdr for Digit {
        fn to_xdr(self,e:&Env)->Bytes {
            Bytes::from_array(e,&[self.0 as u8])
        }
    }
"#;

#[test]
fn custom_results_have_their_own_error_and_the_sdk_blankets_still_resolve() {
    let src = format!(
        r#"{CODECS}
        #[contract] struct Meter;
        #[contractimpl] impl Meter {{
            pub fn read(e:Env,n:u32)->u32 reads {{}} ensures {{result==8}} {{
                let mut visits=0u32;
                let b=<_ as ToXdr>::to_xdr({{visits+=1;Digit(n)}},&e);
                let read:Result<Digit,u32>=FromXdr::from_xdr(&e,&b);
                assert!(visits==1);
                match read {{Ok(v)=>v.0,Err(k)=>k}}
            }}
            pub fn replay(e:Env,n:u32)->u32 reads {{}} ensures {{result==n}} {{
                let b=ToXdr::to_xdr(n,&e);
                <u32 as FromXdr>::from_xdr(&e,&b).unwrap()
            }}
        }}
    "#
    );
    model(&src);
    let reason = proof_error(&src.replace("Ok(Self(8))", "Ok(Self(7))"));
    assert!(reason.contains("ensures"), "{reason}");
}

#[test]
fn a_custom_codec_requires_the_exact_direction_of_the_sdk_trait() {
    let entry = "#[contract]struct C; #[contractimpl]impl C {pub fn run(){}}";
    for (implementation,tr) in [
        ("impl IntoVal<Env,Val> for Digit {fn into_val(&self,e:&Env)->Val{self.0.into_val(e)}}","ToXdr"),
        ("impl TryFromVal<Env,Val> for Digit {type Error=ConversionError;fn try_from_val(_e:&Env,_v:&Val)->Result<Self,Self::Error>{Ok(Self(0))}}","FromXdr"),
        ("impl FromVal<Env,Digit> for Val {fn from_val(e:&Env,v:&Digit)->Self{v.0.into_val(e)}}","ToXdr"),
    ] {
        let message=diagnostic(&format!("{CODECS}{implementation}{entry}"));
        assert!(message.contains(&format!("conflicting SDK implementation of {tr}")),"{message}");
    }

    // IntoVal only supplies ToXdr and cannot be substituted for a decoder.
    let decoder = CODECS.split("impl ToXdr").next().unwrap();
    let src=format!("{decoder} impl IntoVal<Env,Val> for Digit {{fn into_val(&self,e:&Env)->Val{{self.0.into_val(e)}}}} {entry}");
    compile_unverified(&contract(&src)).unwrap();

    for (item,implementation,tr) in [
        ("#[contracttype] struct Digit(u32);","impl ToXdr for Digit {fn to_xdr(self,e:&Env)->Bytes{Bytes::new(e)}}","ToXdr"),
        ("#[contracttype] struct Digit(u32);","impl FromXdr for Digit {type Error=u32;fn from_xdr(e:&Env,b:&Bytes)->Result<Self,Self::Error>{Err(0)}}","FromXdr"),
        ("#[contracterror] #[repr(u32)] enum Fault {Bad=1}","impl SpecShakingMarker for Fault {}","SpecShakingMarker"),
    ] {
        let message=diagnostic(&format!("{item}{implementation}{entry}"));
        assert!(message.contains(&format!("conflicting SDK implementation of {tr}")),"{message}");
    }
}

const PREVIEW: &str = r#"
    use soroban_sdk::{Event,SpecShakingMarker};
    struct Preview(u32);
    impl Event for Preview {
        fn topics(&self,e:&Env)->Vec<Val>{Vec::new(e)}
        fn data(&self,e:&Env)->Val{self.0.into_val(e)}
        fn publish(&self,e:&Env) { let _=self.data(e); }
    }
"#;

fn run(decl: &str, body: &str) -> String {
    format!("{decl} #[contract]struct C;#[contractimpl]impl C{{pub fn run(e:Env,n:u32){{{body}}}}}")
}

#[test]
fn topics_and_data_are_available_without_the_publication_marker() {
    let declaration = PREVIEW.replace("fn publish(&self,e:&Env) { let _=self.data(e); }", "");
    for decl in [PREVIEW, &declaration] {
        let src = run(
            decl,
            "let p=Preview(n);let _=p.topics(&e);let _=Event::data(&p,&e);",
        );
        compile_unverified(&contract(&src)).unwrap();
        for body in [
            "Event::publish(&Preview(n),&e);",
            "e.events().publish_event(&Preview(n));",
        ] {
            let message = diagnostic(&run(decl, body));
            assert!(message.contains("SpecShakingMarker"), "{message}");
        }
    }
    let message = diagnostic(&run(PREVIEW, "let p=Preview(n);p.publish(&e);"));
    assert!(message.contains("SpecShakingMarker"), "{message}");
}

#[test]
fn synthesized_events_and_ordinary_associated_methods_keep_their_owners() {
    let mixed = format!(
        r#"{PREVIEW}
        #[contractevent] pub struct Derived {{ pub n:u32 }}
        struct Label(u32);
        impl Label {{
            fn data(v:u32)->u32 {{ v }}
            fn from_xdr(v:u32)->Self {{ Self(v) }}
        }}
        fn topics(n:u32)->u32 {{ n }}
    "#
    );
    let src = run(
        &mixed,
        r#"
        let v=Derived{n};
        let _=Event::topics(&v,&e);
        let _=<Derived as Event>::data(&v,&e);
        e.events().publish_event(&v);
        let _=Label::from_xdr(Label::data(topics(n)));
    "#,
    );
    compile_unverified(&contract(&src)).unwrap();
}

#[test]
fn extension_calls_do_not_relax_ownership_or_typed_owner_checks() {
    let declaration = format!("{PREVIEW} impl SpecShakingMarker for Preview {{}} {CODECS}");
    for (body, why) in [
        ("Event::topics(Preview(n),&e);", "borrow the Event"),
        (
            "Event::publish::<Preview>(&Preview(n),&e);",
            "event methods",
        ),
        (
            "e.events().publish_event(&Digit(n));",
            "implementing the SDK Event",
        ),
        (
            "e.events().publish_event::<Preview>(&Digit(n));",
            "expected",
        ),
        ("Preview::data(&Digit(n),&e);", "expected"),
        ("Preview(n).topics(e);", "borrow the Env"),
        ("Event::publish(&Preview(n),n);", "borrow the Env"),
        ("<&Preview as Event>::data(&Preview(n),&e);", "event owner"),
        ("ToXdr::to_xdr(&Digit(n),&e);", "owned"),
        ("(&Digit(n)).to_xdr(&e);", "owned"),
        ("Digit::to_xdr(Digit(n),e);", "borrow the Env"),
        ("Digit::from_xdr(&e,Bytes::new(&e));", "borrow the Bytes"),
        (
            "let _=TryFromVal::from_xdr(&e,&Bytes::new(&e));",
            "FromXdr trait",
        ),
        (
            "let _=<Digit as FromXdr>::from_xdr(e,&Bytes::new(&e));",
            "borrow the Env",
        ),
    ] {
        let message = diagnostic(&run(&declaration, body));
        assert!(message.contains(why), "{body}: {message}");
    }
    let message = diagnostic(&format!(
        "{CODECS} #[contract]struct C;#[contractimpl]impl C{{pub fn run(x:Digit){{}}}}"
    ));
    assert!(message.contains("local"), "{message}");
}

#[test]
fn dot_syntax_copies_a_private_codec_without_consuming_its_borrow() {
    let copy = CODECS.replace("struct Digit", "#[derive(Clone, Copy)] struct Digit");
    let named =
        "let d=Digit(n); let borrowed=&d; let _=borrowed.to_xdr(&e); let _=borrowed.to_xdr(&e);";
    compile_unverified(&contract(&run(&copy, named))).unwrap();
    let message = diagnostic(&run(CODECS, named));
    assert!(message.contains("owned"), "{message}");

    // UFCS takes the exact self type; only dot syntax autodereferences.
    let message = diagnostic(&run(&copy, "let _=ToXdr::to_xdr(&Digit(n), &e);"));
    assert!(message.contains("owned"), "{message}");

    let nested = r#"
        use soroban_sdk::xdr::ToXdr;
        #[derive(Clone, Copy)] struct Part(u32);
        #[derive(Clone, Copy)] enum Packet {
            Empty,
            Pieces(Part, Part, [u8;2], (bool, Option<u32>), Result<u32, Error>),
        }
        impl ToXdr for Packet {fn to_xdr(self,e:&Env)->Bytes{Bytes::new(e)}}
    "#;
    compile_unverified(&contract(&run(
        nested,
        "let _=(&Packet::Empty).to_xdr(&e);",
    )))
    .unwrap();
}

#[test]
fn copy_codec_requires_clone_and_all_fields_of_every_variant_to_be_copy() {
    for declaration in [
        "#[derive(Copy)] struct Packet(u32);",
        "#[derive(Clone, Copy)] struct Packet(Bytes);",
        "#[derive(Clone)] struct Part(u32); #[derive(Clone, Copy)] struct Packet(Part);",
        "#[derive(Clone, Copy)] struct Part(Bytes); #[derive(Clone, Copy)] struct Packet(Option<Part>);",
        "#[derive(Clone, Copy)] enum Packet { Empty, Other((u32,Bytes)) }",
        "extern crate alloc; #[derive(Clone, Copy)] enum Packet { Empty, Node(alloc::boxed::Box<Packet>) }",
    ] {
        let src = format!(
            "{declaration} use soroban_sdk::xdr::ToXdr;
             impl ToXdr for Packet {{fn to_xdr(self,e:&Env)->Bytes{{Bytes::new(e)}}}}"
        );
        let message = diagnostic(&run(&src, ""));
        assert!(message.contains("Copy"), "{declaration}: {message}");
    }
}

#[test]
fn generic_declared_owners_retain_their_arguments_on_static_calls() {
    let declaration = r#"
        use soroban_sdk::xdr::{FromXdr,ToXdr};
        struct Entry<T>(T);
        impl<T> FromXdr for Entry<T> {
            type Error = u32;
            fn from_xdr(_e:&Env,_b:&Bytes)->Result<Self,Self::Error> {
                Err(42)
            }
        }
        impl<T> ToXdr for Entry<T> {
            fn to_xdr(self,e:&Env)->Bytes {Bytes::new(e)}
        }
        impl<T> SpecShakingMarker for Entry<T> {}
        impl<T> Event for Entry<T> {
            fn topics(&self,e:&Env)->Vec<Val>{ Vec::new(e) }
            fn data(&self,e:&Env)->Val{ true.into_val(e) }
        }
    "#;
    let source=run(declaration,"let v=Entry::<u32>(n); Entry::<u32>::publish(&v,&e); let b=Entry::<u32>::to_xdr(v,&e);let _=Entry::<u32>::from_xdr(&e,&b);let _=<Entry<u32> as FromXdr>::from_xdr(&e,&b);");
    compile_unverified(&contract(&source)).unwrap();
}

#[test]
fn a_private_trait_with_an_sdk_spelling_stays_local() {
    let local = r#"
        trait Event { fn publish(&self, n:u32)->u32; }
        struct Charge(u32);
        impl Event for Charge {fn publish(&self,n:u32)->u32{self.0+n}}
        #[contract] struct C;
        #[contractimpl] impl C {
            pub fn apply(n:u32)->u32 reads {} ensures {result==n} {
                Event::publish(&Charge(0),n)
            }
        }
    "#;
    model(local);
}

#[test]
fn a_private_enum_codec_is_also_available_in_standalone_entries() {
    model(
        r#"
        use soroban_sdk::xdr::FromXdr;
        enum Status { Missing, Stored }
        impl FromXdr for Status {
            type Error = i32;
            fn from_xdr(_env:&Env, b:&Bytes)->Result<Self,Self::Error> {
                if b.len()==0 {Ok(Self::Missing)} else {Err(-7)}
            }
        }
        #[contract]
        pub fn empty(e:Env)->bool reads {} ensures {result} {
            let bytes=Bytes::new(&e);
            matches!(Status::from_xdr(&e,&bytes),Ok(Status::Missing))
        }
    "#,
    );
}

#[test]
fn marker_then_topics_then_data_publish_a_single_checked_effect() {
    let source = r#"
        use soroban_sdk::{Event,SpecShakingMarker,vec};
        struct Notice { n:u32 }
        impl Event for Notice {
            fn topics(&self,e:&Env)->Vec<Val> { vec![e,self.n.into_val(e)] }
            fn data(&self,e:&Env)->Val { self.n.into_val(e) }
        }
        impl SpecShakingMarker for Notice {}
        #[contract]struct C;
        #[contractimpl]impl C {
            pub fn send(e:Env,n:u32)
                reads {} emits {e.events().publish(vec![&e,n.into_val(&e)],n)}
            {
                Notice{n}.publish(&e);
            }
        }
    "#;
    model(source);
    let reason = proof_error(&source.replace(
        "Notice{n}.publish(&e);",
        "Notice{n}.publish(&e); Notice{n}.publish(&e);",
    ));
    assert!(reason.contains("emits"), "{reason}");
}
