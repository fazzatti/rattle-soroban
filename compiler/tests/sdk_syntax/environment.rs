use crate::{contract, error, model, rejected};
use rattle_soroban::compile_unverified;

#[test]
fn injected_and_captured_default_envs_have_one_post_state() {
    let body = r#"
    const KEY: Symbol = symbol_short!("SCORE");
    #[contractimpl] impl Test {
        pub fn ambient(e: Env, n: u32) -> (u32, u32, u32)
            reads { instance[KEY] }
            modifies { instance[KEY] }
            traps_if { n == u32::MAX }
            ensures { result.0 == n && result.1 == n + 1 }
            ensures { result.2 == e.ledger().sequence() }
            ensures { instance[KEY] == Some(result.1) }
        {
            let guest = Env::default();
            guest.storage().instance().set(&KEY, &n);
            let seen: u32 = e.storage().instance().get(&KEY).unwrap();
            e.storage().instance().set(&KEY, &(seen + 1));
            let read = || guest.storage().instance().get::<_, u32>(&KEY).unwrap();
            (seen, read(), Env::default().ledger().sequence())
        }

        pub fn ambient_read() -> u32
            reads { instance[KEY] }
            ensures { result == instance[KEY].unwrap_or(0) }
        {
            let guest: Env = Default::default();
            guest.storage().instance().get::<_, u32>(&KEY).unwrap_or(0)
        }
    }"#;
    model(body);
    assert!(rejected(&body.replace("seen + 1", "seen + 2")).contains("ensures"));
    assert!(
        rejected(&body.replace("modifies { instance[KEY] }", "modifies {}")).contains("modifies")
    );
}

#[test]
fn omitted_implicit_env_keeps_the_identical_guest_abi_and_instructions() {
    let body = "#[contractimpl] impl Test { pub fn height() -> u32 { Env::default().ledger().sequence() } }";
    let injected = body
        .replace("height()", "height(e: Env)")
        .replace("Env::default()", "e");
    let emit = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    assert_eq!(emit(body), emit(&injected));
}

#[test]
fn zero_argument_guest_constructors_support_services_and_env_arguments() {
    let body = r#"
    use soroban_sdk::Env as Session;
    fn height(e:&Env) -> u32 { e.ledger().sequence() }
    #[contractimpl] impl Test {
        pub fn probe(e:Env) -> (Address, u32, u32, u32)
            reads {}
            ensures {result.0 == e.current_contract_address()}
            ensures {result.1 == e.ledger().sequence() && result.2 == result.1}
            ensures {result.3 == 2}
        {
            let guest: Session = Session::default();
            let bound: &Env = &soroban_sdk::Env::default();
            let copy: Env = guest.clone();
            let read = move || height(&copy);
            let data = Bytes::from_array(&Default::default(), &[0,1]);
            (bound.current_contract_address(), read(), height(&Env::default()), data.len())
        }
    }"#;
    model(body);
    assert!(rejected(&body.replace("result.3 == 2", "result.3 == 1")).contains("ensures"));
}

#[test]
fn qualified_defaults_only_infer_guest_handles_in_explicit_env_positions() {
    for init in [
        "<Env>::default()",
        "<Env as Default>::default()",
        "<Env as core::default::Default>::default()",
        "core::default::Default::default()",
    ] {
        model(&format!(
            r#"#[contractimpl] impl Test {{
            pub fn run(e:Env) -> u64
                reads {{}}
                ensures {{result == e.ledger().timestamp()}}
            {{
                let other: Env = {init};
                other.ledger().timestamp()
            }}
        }}"#
        ));
    }
    model("#[contractimpl] impl Test { pub fn zero() -> u32 ensures {result == 0} {let number:u32=Default::default(); number} }");
}

#[test]
fn the_environment_of_a_temporary_client_evaluates_its_address_once() {
    let body = r#"#[contractimpl] impl Test {
        pub fn run(e:Env,a:Address) -> (u32,u32)
            reads {}
            ensures {result.0 == e.ledger().sequence() && result.1 == 1}
        {
            let mut count = 0u32;
            let alias:Env = TestClient::new(&Env::default(), &{ count += 1; a }).env;
            (alias.ledger().sequence(),count)
        }
    }"#;
    model(body);
    model(&body.replace("Env::default()", "Default::default()"));
    assert!(rejected(&body.replace("count += 1", "count += 2")).contains("ensures"));
}

#[test]
fn token_metadata_resolves_a_temporary_env_without_any_injected_name() {
    model(
        r#"
    use soroban_token_sdk::{metadata::{Metadata,TokenMetadata},TokenUtils};
    #[contractimpl] impl Test {
        pub fn save(name:String, symbol:String) -> u32
            modifies {instance[symbol_short!("METADATA")]}
            ensures {result == 9}
        {
            let value=TokenMetadata{decimal:9,name,symbol};
            let e=Env::default();
            Metadata::new(&e).set_metadata(&value);
            TokenUtils::new(&Env::default()).metadata().get_metadata().decimal
        }
    }"#,
    );
}

#[test]
fn a_local_type_named_env_never_becomes_a_guest_handle() {
    let body = r#"#[contracttype] #[derive(Default)] pub struct Counter {pub score:u32}
        use crate::Counter as Env;
        #[contractimpl] impl Test { pub fn load() -> u32 ensures {result==0} {
            let local:Env=Env::default(); local.score
        }}"#;
    model(body);
    let msg = error(&body.replace("local.score", "local.ledger().sequence()"));
    assert!(msg.contains("ledger"), "{msg}");
    assert!(error("#[contracttype] struct Env {score:u32}").contains("reserved declaration Env"));
}

#[test]
fn invalid_defaults_cannot_erase_an_argument_effect_or_forge_an_env() {
    let body="#[contractimpl] impl Test { pub fn run(e:Env)->u32 { let guest:Env = BAD; guest.ledger().sequence() } }";
    for value in [
        "Env::default(e.storage().instance().remove(&1u32))",
        "Env::default::<u32>()",
        "(|| Env::default())()",
        "Env::new()",
        "<u32 as Default>::default()",
        "Other::default()",
        "<Env as Other>::default()",
        "e.ledger()",
        "42u32",
    ] {
        let msg = error(&body.replace("BAD", value));
        assert!(msg.contains("expected the guest Env"), "{value}: {msg}");
    }
    assert!(error(&body.replace("BAD", "&e")).contains("matching immutable Env"));
    assert!(error(&body.replace("BAD", "e else {return 0;}")).contains("matching immutable Env"));
    assert!(error(
        &body
            .replace("BAD", "Env::default()")
            .replace("guest:Env", "guest:u32")
    )
    .contains("SDK handle"));
    assert!(error(
        &body
            .replace("BAD", "Env::default()")
            .replace("guest:Env", "e:Env")
    )
    .contains("reserved handle name"));
}

#[test]
fn an_arm_shadows_the_environment_only_until_the_end_of_the_arm() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn check(e: Env, n: u32)->(u32,u32)
                reads {}
                ensures { result.0 == n && result.1 == e.ledger().sequence() }
            {
                let value = match Some(n) {
                    Some(e) => { let read = || e; read() },
                    None => e.ledger().sequence()
                };
                (value, e.ledger().sequence())
            }
        }
    "#;
    for env in ["Env", "&Env"] {
        let body = body.replace("e: Env", &format!("e: {env}"));
        model(&body);
        for invalid in [
            "e.ledger().sequence()",
            "{ let read = || e.ledger().sequence(); read() }",
        ] {
            let bad = body.replace("{ let read = || e; read() }", invalid);
            let why = error(&bad);
            assert!(
                why.contains("ledger") || why.contains("u32") || why.contains("U32"),
                "{why}"
            );
        }
    }
}

#[test]
fn inline_helper_parameters_cannot_repeat_the_environment_name() {
    let bad = r#"
        fn take(e:&Env,e:&mut u32) { *e = 3; }
        #[contractimpl] impl Test {
            pub fn entry(e:Env)->u32 {
                let mut n = 1u32;
                take(&e,&mut n);
                n
            }
        }
    "#;
    let why = error(bad);
    assert!(why.contains("reserved local e"), "{why}");
}
