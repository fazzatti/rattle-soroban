use crate::{contract, model, rejected};
use rattle_soroban::{compile, compile_unverified};

const BODY: &str = r#"
    #[contracttype] enum Key { Entry(BytesN<32>), Count }
    #[contracterror] #[repr(u32)] pub enum Denied { Empty=13 }
    #[contractimpl] impl Test {
        pub fn register(env:Env, keys:Vec<BytesN<32>>) -> Result<(),Denied>
            // registration
        {
            if keys.is_empty() { return Err(Denied::Empty); }
            let mut count: u32 = 0;
            for value in keys.iter() {
                let entry = Key::Entry(value);
                if !env.storage().instance().has(&entry) {
                    env.storage().instance().set(&entry,&());
                    count += 1;
                }
            }
            env.storage().instance().set(&Key::Count,&count);
            Ok(())
        }
    }"#;

const RULES: &str = r#"
    reads {}
    traps_if { keys.is_empty() }
    modifies { instance[Key::Count] }
    ensures { instance[Key::Count].unwrap() <= keys.len() }
    reads { for i in 0..keys.len() { instance[Key::Entry(keys.get_unchecked(i))] } }
    modifies { for i in 0..keys.len() { instance[Key::Entry(keys.get_unchecked(i))] } }
    ensures { for i in 0..keys.len() { instance[Key::Entry(keys.get_unchecked(i))].is_some() } }
"#;

fn checked() -> String {
    BODY.replace("// registration", RULES)
}

#[test]
fn distinct_new_members_are_counted_only_once() {
    let source = checked();
    model(&source);
    let checked = compile(&contract(&source), true).unwrap().wasm;
    assert_eq!(checked, compile_unverified(&contract(BODY)).unwrap().wasm);
}

#[test]
fn a_registration_cannot_assume_away_short_inputs() {
    let body = checked().replace("reads {}", "requires { keys.len() > 1 } reads {}");
    let err = compile(&contract(&body), true)
        .err()
        .expect("accepted a global registration assumption");
    assert!(err.contains("put requires inside a per-item rule"), "{err}");
}

#[test]
fn repeated_or_existing_keys_need_not_increase_the_count() {
    let err = rejected(&checked().replace("<= keys.len()", "== keys.len()"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn source_preserves_actual_guard_count_and_post_loop_commit() {
    for (from, to) in [
        ("count += 1;", "count += 2;"),
        ("count: u32 = 0", "count: u32 = 1"),
        ("&Key::Count,&count", "&Key::Count,&1u32"),
        ("if !env.storage()", "if env.storage()"),
        ("if keys.is_empty()", "if keys.len() == 1"),
        (
            "let entry = Key::Entry(value);",
            "let entry = Key::Entry(keys.get_unchecked(0));",
        ),
        (
            "let entry = Key::Entry(value);",
            "let _ = value; let entry = Key::Entry(value);",
        ),
        ("&Key::Count,&count", "&Key::Count,&(count+1)"),
    ] {
        let body = contract(&checked().replace(from, to));
        compile_unverified(&body).unwrap();
        let err = compile(&body, true).err().expect("accepted a changed fold");
        assert!(err.contains("missing member"), "{from}: {err}");
    }
}

#[test]
fn reports_unpermitted_loop_and_commit_effects_separately() {
    for (from, to, why) in [
        (
            "modifies { instance[Key::Count] }",
            "modifies {}",
            "modifies",
        ),
        (
            "traps_if { keys.is_empty() }",
            "traps_if { keys.len() == 1 }",
            "traps_if",
        ),
        (
            "reads { for i in 0..keys.len() { instance[Key::Entry(keys.get_unchecked(i))] } }",
            "reads { for i in 0..keys.len() {} }",
            "reads",
        ),
        (
            "modifies { for i in 0..keys.len() { instance[Key::Entry(keys.get_unchecked(i))] } }",
            "modifies { for i in 0..keys.len() {} }",
            "modifies",
        ),
        (".is_some()", ".is_none()", "ensures"),
    ] {
        let err = rejected(&checked().replace(from, to));
        assert!(err.contains(why), "{from}: {err}");
    }
}

#[test]
fn no_cross_phase_claim_is_allowed_to_observe_stale_state() {
    for (from,to) in [
        ("instance[Key::Count].unwrap() <= keys.len()","if keys.is_empty() { true } else { instance[Key::Entry(keys.get_unchecked(0))].is_none() }"),
        ("instance[Key::Count].unwrap() <= keys.len()","old(instance[Key::Count]).is_none()"),
        ("instance[Key::Entry(keys.get_unchecked(i))].is_some()", "instance[Key::Count].is_none()"),
    ]{
        let err = compile(&contract(&checked().replace(from,to)),true).err().unwrap();
        assert!(err.contains("membership rules"),"{from}: {err}");
    }
}

#[test]
fn uses_real_storage_categories_and_an_arbitrary_key_type() {
    let altered = checked()
        .replace("BytesN<32>", "Address")
        .replace("instance", "persistent");
    model(&altered);
    model(
        &checked()
            .replace("BytesN<32>", "u32")
            .replace("instance", "temporary"),
    );
}
