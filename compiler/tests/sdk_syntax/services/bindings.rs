use crate::{error, model, rejected};

#[test]
fn service_aliases_survive_a_macro_in_an_inline_module() {
    let body = r#"
        mod context {
            use soroban_sdk::{ledger::Ledger as Clock, Env};
            macro_rules! now { ($e:expr) => { Clock::sequence(&$e.ledger()) } }
            pub fn current(e:&Env)->u32 { now!(e) }
        }
        #[contractimpl] impl Test {
            pub fn tick(e: Env)->u32 { context::current(&e) }
        }"#;
    let compile = |source: &str| {
        crate::compile_unverified(&crate::contract(source))
            .unwrap()
            .wasm
    };
    let direct = body.replace("now!(e)", "e.ledger().sequence()");
    assert_eq!(compile(body), compile(&direct));
}

#[test]
fn service_dispatch_keeps_event_arguments_and_packed_topics_in_sequence() {
    let source = r#"
        use soroban_sdk::events::Events;
        #[contractevent(data_format="vec")]
        pub struct Change { #[topic] pub owner:u32, pub before:u32, pub after:u32 }
        fn packed<T: ConstructorArgs + Topics>(e:&Env,args:T)->Vec<Val> {
            args.into_val(e)
        }
        #[contractimpl] impl Test {
            pub fn record(e:Env,owner:u32,from:u32,to:u32)->(Val,Vec<Val>)
                emits { Change(owner,from,to) }
            {
                let bus:Events=e.events();
                let event=Change{owner,before:from,after:to};
                let data=Event::data(&event,&e);
                Events::publish_event(&bus,&event);
                (data,packed(&e,(from,to)))
            }
        }"#;
    model(source);
    assert!(
        rejected(&source.replace("Change(owner,from,to)", "Change(owner,to,from)"))
            .contains("emits")
    );
}

#[test]
fn service_names_constrain_receivers_and_preserve_ledger_domains() {
    let body = r#"
        use soroban_sdk::storage::{Persistent as Stable, Storage, Temporary};
        use soroban_sdk::ledger::Ledger as Current;
        #[contractimpl] impl Test {
            pub fn record(e:Env, key:u32, n:u32) -> (u32,bool,u32)
                modifies { persistent[key], temporary[key] }
                ensures { result.0 == n && result.1 && result.2 == e.ledger().sequence() }
            {
                let root: Storage = Env::storage(&e);
                let primary: Stable = Storage::persistent(&root);
                let alias: &Stable = &primary;
                let cache: Temporary = root.temporary();
                let ledger: &Current = &e.ledger();
                Stable::set(alias, &key, &n);
                cache.set(&key, &true);
                let saved = <Stable>::get::<u32,u32>(&primary,&key);
                (saved.unwrap(), Temporary::has(&cache,&key), Current::sequence(ledger))
            }
        }"#;
    model(body);
    assert!(rejected(&body.replace("result.0 == n", "result.0 != n")).contains("ensures"));
    let bad = body.replace("Storage::persistent(&root)", "root.temporary()");
    assert!(error(&bad).contains("matching Persistent service"));
    let bad = body.replace("Stable::set(alias", "Stable::set(&cache");
    assert!(error(&bad).contains("Persistent service receiver"));
}

#[test]
fn service_imports_never_replace_an_unrelated_local_type() {
    model(
        r#"
        use soroban_sdk::ledger::Ledger as Clock;
        struct Ledger { value:u32 }
        #[contractimpl] impl Test {
            pub fn tick(e:Env) -> u32 reads {} ensures {result == e.ledger().sequence()} {
                let clock: Clock = Env::ledger(&e);
                let item: Ledger = Ledger { value: Clock::sequence(&clock) };
                item.value
            }
        }"#,
    );
}

#[test]
fn a_reference_can_feed_a_qualified_service_accessor() {
    for env in ["&e", "&Default::default()"] {
        model(&format!(
            r#"
            use soroban_sdk::ledger::Ledger;
            #[contractimpl] impl Test {{
                pub fn tick(e:Env) -> u32 reads {{}} ensures {{result == e.ledger().sequence()}} {{
                    let alias:&Env={env};
                    let clock:Ledger=Env::ledger(alias);
                    let next:Ledger=Env::ledger(e.prng().env());
                    assert!(clock.sequence()==next.sequence());
                    Ledger::sequence(&clock)
                }}
            }}"#
        ));
    }
}

#[test]
fn an_inline_deployer_retains_its_receiver_shape_and_argument_effects() {
    let code = r#"
        use soroban_sdk::deploy::{Deployer,DeployerWithAddress,DeployerWithAsset};
        #[contractimpl] impl Test {
            pub fn predict(e:Env,salt:BytesN<32>)->(Address,u32)
                uses { get_contract_id }
                ensures { result.1 == 1 }
            {
                let mut calls=0u32;
                let addr=DeployerWithAddress::deployed_address(
                    &Deployer::with_current_contract(&e.deployer(), {calls+=1; salt}));
                (addr,calls)
            }
        }"#;
    model(code);
    let wrong = code.replace("DeployerWithAddress::", "DeployerWithAsset::");
    assert!(error(&wrong).contains("DeployerWithAsset service receiver"));
}

#[test]
fn typed_services_are_local_and_deployment_arguments_are_captured_once() {
    let source = r#"
        use soroban_sdk::deploy::{Deployer, DeployerWithAddress, DeployerWithAsset};
        use soroban_sdk::{crypto, events::Events, logs::Logs, storage::*, prng::Prng};
        use soroban_sdk::executable_refs::ExecutableRefs;
        use soroban_sdk::custom_account::CustomAccount;
        #[contractimpl] impl Test {
            pub fn ids(e:Env,s:BytesN<32>,asset:Bytes)->(Address,Address,u32)
                uses { get_contract_id, get_asset_contract_id }
                ensures { result.2 == 1 }
            {
                let info: Logs = e.logs();
                Logs::add(&info, "resolve", &[]);
                let events: Events = e.events();
                let refs: ExecutableRefs = e.executable_refs();
                let local: Instance = e.storage().instance();
                let auth: CustomAccount = e.custom_account();
                let prng: Prng = Env::prng(&e);
                let services: crypto::Crypto = e.crypto();
                let group: crypto::bls12_381::Bls12_381 = services.bls12_381();
                let other: crypto::bn254::Bn254 = crypto::Crypto::bn254(&services);
                let advanced: crypto::CryptoHazmat = e.crypto_hazmat();
                let d: Deployer = e.deployer();
                let mut count = 0u32;
                let custom: DeployerWithAddress =
                    Deployer::with_current_contract(&d, { count+=1; s });
                let token: DeployerWithAsset = d.with_stellar_asset(asset);
                let first=DeployerWithAddress::deployed_address(&custom);
                let second=DeployerWithAsset::deployed_address(&token);
                (first,second,count)
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("count+=1", "count+=2")).contains("ensures"));
    let bad = source.replace("deployed_address(&custom)", "deployed_address(&token)");
    assert!(error(&bad).contains("DeployerWithAddress service receiver"));
}

#[test]
fn a_mismatch_or_wrong_borrow_cannot_silently_choose_another_scope() {
    let base = r#"
        use soroban_sdk::storage::*;
        #[contractimpl] impl Test {
            pub fn bad(e:Env)->bool {
                let store: Persistent = e.storage().persistent();
                Persistent::has(&store,&1u32)
            }
        }"#;
    for (old, new, why) in [
        ("&store", "store", "borrow the Persistent"),
        (
            "Persistent::has(&store,&1u32)",
            "Persistent::has()",
            "needs a receiver",
        ),
        (
            "store: Persistent",
            "store: &Persistent",
            "matching &Persistent",
        ),
        (
            "store: Persistent",
            "store: Persistent<u32>",
            "take no parameters",
        ),
        ("store: Persistent", "mut store: Persistent", "immutable"),
        (
            "e.storage().persistent()",
            "&e.storage().persistent()",
            "matching Persistent",
        ),
        ("e.storage().persistent()", "9u32", "matching Persistent"),
        (
            "e.storage().persistent()",
            "e.storage().persistent() else {return false;}",
            "matching Persistent",
        ),
        (
            "e.storage().persistent()",
            "Storage::persistent::<u32>(&e.storage())",
            "matching Persistent",
        ),
        (
            "Persistent::has(&store",
            "Temporary::has(&store",
            "Temporary service receiver",
        ),
    ] {
        let msg = error(&base.replace(old, new));
        assert!(msg.contains(why), "{new}: {msg}");
    }
    let msg=error("use soroban_sdk::ledger::Ledger; #[contractimpl] impl Test { pub fn bad(s:Ledger)->u32 {s.sequence()} }");
    assert!(msg.contains("Ledger") || msg.contains("type"), "{msg}");
}
