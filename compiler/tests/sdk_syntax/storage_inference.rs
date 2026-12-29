//! Each getter is the only source of type information for its slot.
use crate::{contract, error, model, rejected};
use rattle_soroban::compile_unverified;

#[test]
fn collection_defaults_and_required_owners_use_the_same_wire_types_as_explicit_gets() {
    let source = contract(
        r#"#[contractimpl] impl Test {
            pub fn ids(e:Env)->Vec<u32> {
                e.storage().instance().get(&1u32).unwrap_or_else(|| Vec::new(&e))
            }
            pub fn owner(e:Env)->Address {
                let entries = e.storage().persistent();
                (entries.get::<u32,_>(&2)).expect("missing owner")
            }
            pub fn header(e:Env)->u32 {
                let data: [u8; 4] = e.storage().temporary().get(&3u32).expect("no data");
                data[0] as u32
            }
        }"#,
    );
    let typed = source
        .replace("get(&1u32)", "get::<_,Vec<u32>>(&1u32)")
        .replace("get::<u32,_>", "get::<u32,Address>")
        .replace("get(&3u32)", "get::<_,[u8; 4]>(&3u32)");
    assert_eq!(
        compile_unverified(&source).unwrap().wasm,
        compile_unverified(&typed).unwrap().wasm
    );
}

#[test]
fn inferred_lookup_evaluates_the_key_once_and_the_callback_only_on_a_miss() {
    let source = r#"#[contractimpl] impl Test {
        pub fn lookup(e:Env)->(u32,u32)
            reads { instance[1u32] }
            ensures { result.0 == old(instance[1u32]).unwrap_or(41) }
            ensures { result.1 == if old(instance[1u32]).is_none() { 12u32 } else { 1u32 } }
        {
            let mut trace = 0u32;
            let value: u32 = e.storage().instance().get(&{ trace += 1; 1u32 })
                .unwrap_or_else(|| { trace = trace * 10 + 2; 41 });
            (value,trace)
        }
    }"#;
    model(source);
    for wrong in [
        source.replace("unwrap_or(41)", "unwrap_or(42)"),
        source.replace("else { 1u32 }", "else { 12u32 }"),
    ] {
        assert!(rejected(&wrong).contains("ensures"));
    }
}

#[test]
fn inferred_expect_still_traps_on_a_missing_entry() {
    let source = r#"#[contractimpl] impl Test {
        pub fn required(e:Env, key:u32)->i128
            reads { persistent[key] }
            traps_if { old(persistent[key]).is_none() }
            ensures { old(persistent[key]) == Some(result) }
        {
            e.storage().persistent().get(&key).expect("uninitialized")
        }
    }"#;
    model(source);
    assert!(rejected(&source.replace("is_none()", "is_some()")).contains("traps_if"));
}

#[test]
fn inferred_get_keeps_explicit_types_and_callback_diagnostics() {
    for (body, diagnostic) in [
        ("s.get(&1u32).expect(true)", "literal message"),
        (
            "s.get(&1u32).unwrap_or_else()",
            "unwrap_or_else expects 1 arguments, got 0",
        ),
        (
            "s.get(&1u32).unwrap_or_default(7u32)",
            "unwrap_or_default expects 0 arguments, got 1",
        ),
        (
            "s.get(&1u32).unwrap_or(7u32,8u32)",
            "unwrap_or expects 1 arguments, got 2",
        ),
        ("s.get(&1u32).unwrap_or_else(|_| 7u32)", "callback"),
        ("s.get(&1u32).unwrap_or_else(|| false)", "U32"),
        ("s.get::<_,u64>(&1u32).expect(\"amount\")", "U64"),
        ("s.get::<u32,_>(&false).expect(\"amount\")", "U32"),
        (
            "let v = s.get(&1u32).expect(\"value\"); 0u32",
            "cannot infer",
        ),
    ] {
        let message = error(&format!(
            "#[contractimpl] impl Test {{ pub fn run(e:Env)->u32 {{
                let s = e.storage().temporary(); {body}
            }} }}"
        ));
        assert!(message.contains(diagnostic), "{body}: {message}");
    }
}

#[test]
fn an_unannotated_binding_can_take_its_type_from_a_lazy_default() {
    let example = r#"fn fee() -> u32 { 7u32 }
        #[contractimpl] impl Test {
            pub fn cost(e:Env, key:u32)->u32 reads { temporary[key] }
                ensures { result == old(temporary[key]).unwrap_or(7u32) }
            {
                let amount = e.storage().temporary().get(&key).unwrap_or_else(fee);
                amount
            }
            pub fn count(e:Env, key:u32)->u32 reads { persistent[key] } {
                let entries = e.storage().persistent().get(&key)
                    .unwrap_or_else(|| Vec::<u32>::new(&e));
                entries.len()
            }
        }"#;
    model(example);
    let explicit = example
        .replace("temporary().get(&key)", "temporary().get::<_,u32>(&key)")
        .replace(
            "persistent().get(&key)",
            "persistent().get::<_,Vec<u32>>(&key)",
        );
    let bytes = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    assert_eq!(bytes(example), bytes(&explicit));
    assert!(rejected(&example.replace("7u32 }", "8u32 }")).contains("ensures"));
}
