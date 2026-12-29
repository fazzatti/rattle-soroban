//! A blanket implementation for one SDK conversion, bound or method
//! spelling must not change the meaning of a different call.
use crate::{compile_unverified, contract, error, model, rejected};

const AMOUNT: &str = r#"
    struct Amount(u32);
    impl TryFromVal<Env, Val> for Amount {
        type Error = ConversionError;
        fn try_from_val(e: &Env, raw: &Val) -> Result<Self, Self::Error> {
            Ok(Self(u32::try_from_val(e, raw)?))
        }
    }
    impl TryFromVal<Env, Amount> for Val {
        type Error = ConversionError;
        fn try_from_val(e: &Env, amount: &Amount) -> Result<Self, Self::Error> {
            Ok(amount.0.into_val(e))
        }
    }
"#;

#[test]
fn private_codecs_leave_inferred_optional_words_on_the_sdk_path() {
    // Inference for the second entry sees the first entry's local
    // Option<Val>. Serialization discards its tag only at insertion.
    let source = format!(
        r#"{AMOUNT}
        #[contractimpl] impl Test {{
            pub fn observe(e: Env, raw: Val) -> (bool, bool, bool)
                reads {{}}
                ensures {{ result == (true, raw.is_void(), true) }}
            {{
                let item = Some(raw);
                let present = item.is_some();
                let rows = map![&e, (7u32, item), (8u32, Some(Val::VOID.to_val()))];
                (present, rows.get_unchecked(7).is_none(), rows.get_unchecked(8).is_none())
            }}
        }}"#
    );
    model(&source);
    for other in [
        source.replace("item.is_some()", "item.is_none()"),
        source.replace("get_unchecked(7)", "get_unchecked(8)"),
        source.replace("get_unchecked(8)", "get_unchecked(7)"),
    ] {
        let message = rejected(&other);
        assert!(message.contains("ensures"), "{message}");
    }
}

#[test]
fn lazy_collections_of_private_items_need_an_explicit_word_view() {
    let source = |body: &str| {
        format!(
            r#"{AMOUNT}
        #[contractimpl] impl Test {{
            pub fn read(e: Env, n: u32) -> u32 {{
                let items = Vec::<Amount>::from_array(&e, [Amount(n)]);
                let numbers = Vec::<u32>::from_array(&e, [n]);
                {body}
            }}
        }}"#
        )
    };
    let good = source(
        r#"
        let words: Vec<Val> = items.into_val(&e);
        let amounts: Vec<Amount> = (&words).into_val(&e);
        let values = Vec::<u32>::from_val(&e, &&words);
        amounts.get_unchecked(0).0 ^ values.get_unchecked(0) ^ numbers.get_unchecked(0)
    "#,
    );
    compile_unverified(&contract(&good)).unwrap();
    for bad in [
        "let v:Vec<u32> = items.into_val(&e); v.len()",
        "let v:Vec<Amount> = numbers.into_val(&e); v.len()",
        "let a=Map::<u32,Amount>::new(&e); let b:Map<u32,Val>=a.into_val(&e); b.len()",
        "let a=Map::<u32,Val>::new(&e); let b:Map<u32,Amount>=a.into_val(&e); b.len()",
        "let a:[u32;2]=(Amount(n),n).into_val(&e); a[0]",
        "let a:(Amount,u32)=[n,n].into_val(&e); a.0.0",
    ] {
        let message = error(&source(bad));
        assert!(message.contains("through Val"), "{bad}: {message}");
    }
}

#[test]
fn fixed_byte_error_projections_require_the_exact_width_and_byte_type() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn convert(e: Env, n: u32) -> u32 {
                let fixed: Result<BytesN<4>, <BytesN<4> as TryFromVal<Env, [u8; 4]>>::Error>
                    = BytesN::<4>::try_from_val(&e, &n.to_be_bytes());
                let raw: Result<[u8; 4], <BytesN<4> as TryIntoVal<Env, [u8; 4]>>::Error>
                    = fixed.unwrap().try_into_val(&e);
                let exact: Result<[u8; 4], ConversionError> = raw;
                u32::from_be_bytes(exact.unwrap())
            }
        }"#;
    compile_unverified(&contract(source)).unwrap();
    for bad in [
        source.replace("TryFromVal<Env, [u8; 4]>", "TryFromVal<Env, [u8; 3]>"),
        source.replace("TryIntoVal<Env, [u8; 4]>", "TryIntoVal<Env, [u8; 5]>"),
        source.replace("TryIntoVal<Env, [u8; 4]>", "TryIntoVal<Env, [u16; 4]>"),
    ] {
        let message = error(&bad);
        assert!(message.contains("no SDK implementation"), "{message}");
    }
}

#[test]
fn output_projections_do_not_invent_unwrap_implementations_for_arrays() {
    for owner in ["BytesN<4>", "[u8; 4]", "(u32, bool)"] {
        let message = error(&format!(
            r#"use soroban_sdk::unwrap::UnwrapOptimized;
            #[contractimpl] impl Test {{
                pub fn read(n: u32) -> u32 {{
                    let x: <{owner} as UnwrapOptimized>::Output = n;
                    x
                }}
            }}"#
        ));
        assert!(
            message.contains("no SDK implementation"),
            "{owner}: {message}"
        );
    }
}

#[test]
fn an_infallible_helper_requires_the_actual_uninhabited_error() {
    let body = r#"
        use core::convert::Infallible;
        use soroban_sdk::unwrap::UnwrapInfallible;
        fn certain<T: UnwrapInfallible<Output = u32>>(x: T) -> T::Output {
            x.unwrap_infallible()
        }
        #[contractimpl] impl Test {
            pub fn read(n: u32) -> u32 reads {} ensures { result == n } {
                let ok: Result<u32, Infallible> = Ok(n);
                let out: <Result<u32, Infallible> as UnwrapInfallible>::Output =
                    certain::<Result<u32, Infallible>>(ok);
                out
            }
        }"#;
    model(body);
    let message = rejected(&body.replace("Ok(n)", "Ok(0u32)"));
    assert!(message.contains("ensures"), "{message}");
    for err in ["ConversionError", "Error"] {
        // Keep the concrete projection valid. It is the generic bound
        // that must reject the changed argument despite a literal Ok.
        let bad = body
            .replace(
                "ok: Result<u32, Infallible>",
                &format!("ok: Result<u32, {err}>"),
            )
            .replace(
                "certain::<Result<u32, Infallible>>",
                &format!("certain::<Result<u32, {err}>>"),
            );
        let message = error(&bad);
        assert!(
            message.contains("does not implement UnwrapInfallible"),
            "{err}: {message}"
        );
    }
}

#[test]
fn scalar_conversion_to_val_does_not_make_an_argument_list() {
    for marker in ["ConstructorArgs", "Topics"] {
        let source = format!(
            r#"fn accepts<T: {marker}>() -> bool {{ true }}
            #[contractimpl] impl Test {{
                pub fn allowed() -> bool {{
                    accepts::<()>() && accepts::<Vec<Val>>() && accepts::<(u32,)>()
                }}
            }}"#
        );
        compile_unverified(&contract(&source)).unwrap();
        let message = error(&source.replace("(u32,)", "u32"));
        assert!(
            message.contains(&format!("does not implement {marker}")),
            "{message}"
        );
    }
}

#[test]
fn prng_trait_names_do_not_capture_unrelated_calls_or_invent_owners() {
    let source = r#"
        fn gen(n: u32) -> u32 { n }
        struct Card(u32);
        impl Card { fn to_shuffled(n: u32) -> Self { Self(n) } }
        #[contractimpl] impl Test {
            pub fn original(n: u32) -> u32 reads {} ensures { result == n } {
                let card = Card::to_shuffled(gen(n));
                card.0
            }
        }"#;
    model(source);
    let message = rejected(&source.replace("Self(n)", "Self(0)"));
    assert!(message.contains("ensures"), "{message}");
    for (expr, expected) in [
        ("<Card>::gen(&e.prng())", "expected a name"),
        ("Card::<u32>::to_shuffled(&x, &e.prng())", "expected a name"),
        ("Card::to_shuffled(&x, &e.prng())", "unknown function"),
        (
            "Gen::gen::<u64>(&e.prng())",
            "type arguments on the PRNG trait receiver",
        ),
    ] {
        let message = error(&format!(
            r#"use soroban_sdk::prng::{{Gen, ToShuffled}};
            struct Card(u32);
            #[contractimpl] impl Test {{
                pub fn wrong(e: Env) {{ let x = Card(1); let _ = {expr}; }}
            }}"#
        ));
        assert!(message.contains(expected), "{expr}: {message}");
    }
}

#[test]
fn concrete_codecs_require_an_exact_receiver_and_two_shared_arguments() {
    let source = r#"
        struct Amount(u32);
        impl FromVal<Env, u32> for Amount {
            fn from_val(_sdk_input0: &Env, _: &u32) -> Self {
                let _sdk_input1 = 7u32;
                Self(_sdk_input1)
            }
        }
        impl IntoVal<Env, u32> for Amount {
            fn into_val(&self, _: &Env) -> u32 { self.0 }
        }
        #[contractimpl] impl Test {
            pub fn read(e: Env) -> (u32, u32)
                reads {} ensures { result == (7u32, 1u32) }
            {
                let mut calls = 0u32;
                let item = Amount::from_val(&e, &{ calls += 1; calls });
                let value: u32 = item.into_val(&e);
                (value, calls)
            }
        }"#;
    model(source);
    let message = rejected(&source.replace("1u32) }", "0u32) }"));
    assert!(message.contains("ensures"), "{message}");
    for (from, to, reason) in [
        ("&self,", "self: &u32,", "on an inherent method"),
        ("&self,", "&mut self,", "use &self"),
        ("&self,", "&self, extra: &u32,", "needs &Env"),
        ("&Env, _: &u32", "&Env", "needs &Env"),
        ("&Env, _: &u32", "&Env, _: u32", "needs &Env"),
        ("&Env, _: &u32", "&mut Env, _: &u32", "needs &Env"),
        ("&Env, _: &u32", "&Env, _: &mut u32", "needs &Env"),
    ] {
        let message = error(&source.replace(from, to));
        assert!(message.contains(reason), "{to}: {message}");
    }
}
