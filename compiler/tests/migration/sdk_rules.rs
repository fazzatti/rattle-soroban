//! Synthetic SDK sources deliberately use different names and values from
//! the pinned upstream corpus. The generated specification must verify the
//! full method and reject changed behavior under the same clauses.
use super::*;

fn port(src: &str) -> String {
    let c = Case::new();
    project(&c.0, "reference", src);
    let report = run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/reference.rt")).unwrap();
    assert!(
        !report.contains("Add verification rules"),
        "{report}\n{text}"
    );
    assert!(!text.contains("TODO"));
    assert_eq!(fs::read_to_string(c.0.join("src/lib.rs")).unwrap(), src);
    let module = compile(&text, true).unwrap();
    assert_eq!(module.wasm, compile_unverified(src).unwrap().wasm);
    verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
    text
}

fn rejects(text: &str, body: &str, changed: &str) {
    let (before, after) = text.rsplit_once(body).unwrap();
    let edited = format!("{before}{changed}{after}");
    let module = compile(&edited, true).unwrap();
    let error = verify(&module.wasm, &module.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(error.contains("Verification failed"), "{error}\n{edited}");
}

#[test]
fn client_extension_survives_migration_and_enforces_the_same_target() {
    let text = port(
        r#"#![no_std]
use soroban_sdk::{contract,contractimpl,Address,Env};
mod scores {
    use soroban_sdk::{contractclient,Env};
    #[contractclient(name="ScoreClient")]
    pub trait Basic { fn count(e:&Env)->u32; }
    #[contractclient(name="ScoreClient",impl_only=true)]
    pub trait More { fn price(e:Env,x:u32)->u32; }
}
#[contract]
pub struct Relay;
#[contractimpl]
impl Relay {
    pub fn quote(host:Env,target:Address,other:Address,x:u32)->u32 {
        let peer=scores::ScoreClient::new(&host,&target);
        peer.price(&x)
    }
}"#,
    );
    assert!(text.contains("impl_only"), "{text}");
    assert!(text.contains("calls { scores::ScoreClient::new(&host, &target).price(&x) }"));
    assert!(text.contains("ensures { result == response(0) }"));
    rejects(&text, "&target", "&other");
    rejects(&text, "peer.price(&x)", "peer.price(&1u32)");
}

#[test]
fn signer_and_data_owner_are_independent_and_the_delta_is_checked() {
    let text = port(
        r#"#![no_std]
use soroban_sdk::{contract,contractimpl,contracttype,Address,Env};
#[contracttype]
pub enum Key { Balance(Address) }
#[contract]
pub struct Credits;
#[contractimpl]
impl Credits {
    pub fn add(host:Env, delegate:Address, owner:Address, amount:u32) -> u32 {
        delegate.require_auth();
        let slot = Key::Balance(owner.clone());
        let mut score:u32 = host.storage().persistent().get(&slot).unwrap_or_default();
        score += amount;
        host.storage().persistent().set(&slot, &score);
        score
    }
}"#,
    );
    for rule in [
        "requires_auth { delegate }",
        "reads { persistent[Key::Balance(owner)] }",
        "modifies { persistent[Key::Balance(owner)] }",
        "requires { persistent[Key::Balance(owner)].unwrap_or(0) <= u32::MAX - amount }",
        "traps_if { persistent[Key::Balance(owner)].unwrap_or(0) > u32::MAX - amount }",
        "ensures { persistent[Key::Balance(owner)] == Some(result) }",
    ] {
        assert!(text.contains(rule), "{text}");
    }
    rejects(&text, "delegate.require_auth();", "owner.require_auth();");
    rejects(&text, "owner.clone()", "delegate.clone()");
    rejects(&text, "score += amount;", "score += 1;");
}

#[test]
fn publication_and_release_logs_preserve_the_increment_and_instance_extension() {
    let text = port(
        r#"#![no_std]
use soroban_sdk::{contract,contractimpl,contractevent,log,symbol_short,Symbol,Env};
const METER:Symbol=symbol_short!("meter");
#[contractevent(data_format="single-value")]
pub struct Bumped { pub value:u32 }
#[contract]
pub struct Meter;
#[contractimpl]
impl Meter {
    pub fn bump(host:Env) -> u32 {
        let mut next:u32 = host.storage().instance().get(&METER).unwrap_or(0);
        next += 2;
        host.storage().instance().set(&METER,&next);
        Bumped { value: next }.publish(&host);
        next
    }
    pub fn keep(host:Env) -> u32 {
        let mut v:u32=host.storage().instance().get(&METER).unwrap_or(0);
        log!(&host,"prior {}",v);
        v += 1;
        host.storage().instance().set(&METER,&v);
        host.storage().instance().extend_ttl(30,90);
        v
    }
    pub fn trace(host:Env,v:u32) { log!(&host,"value {}",v); }
}"#,
    );
    assert!(text.contains("emits { Bumped(result) }"));
    assert!(text.contains("uses { host.storage().instance().extend_ttl(30, 90) }"));
    rejects(&text, "value: next", "value: 0");
    rejects(&text, "extend_ttl(30,90)", "extend_ttl(31,90)");
}

#[test]
fn checked_limit_proves_both_sides_and_preserves_the_returned_value() {
    let text = port(
        r#"#![no_std]
use soroban_sdk::{contract,contractimpl,contracterror,log,symbol_short,Symbol,Env};
const CAP:u32=13;
const USED:Symbol=symbol_short!("used");
#[contracterror] #[derive(Copy,Clone)] #[repr(u32)]
pub enum Failure { SoldOut=3 }
#[contract]
pub struct Sale;
#[contractimpl]
impl Sale {
    pub fn reserve(host:Env)->Result<u32,Failure> {
        let mut n:u32=host.storage().temporary().get(&USED).unwrap_or(0);
        log!(&host,"sold {}",n);
        n+=1;
        if n<=CAP {
            host.storage().temporary().set(&USED,&n);
            Ok(n)
        } else {
            Err(Failure::SoldOut)
        }
    }
}"#,
    );
    assert!(text.contains("requires { temporary[USED].unwrap_or(0) < CAP }"));
    assert!(text.contains("traps_if { temporary[USED].unwrap_or(0) >= CAP }"));
    assert!(text.contains("ensures { result.is_ok() }"));
    rejects(&text, "if n<=CAP", "if n<CAP");
    rejects(&text, "if n<=CAP", "if n<=CAP+1");
    rejects(&text, "Ok(n)", "Ok(0)");
}

#[test]
fn domains_and_ttl_permissions_have_exact_keys_and_thresholds() {
    let text = port(
        r#"#![no_std]
use soroban_sdk::{contract,contractimpl,contracttype,Env};
#[contracttype]
pub enum Kind { Value }
#[contract]
pub struct Snapshot;
#[contractimpl]
impl Snapshot {
    pub fn initialize(e:Env) {
        e.storage().persistent().set(&Kind::Value,&9);
        e.storage().instance().set(&Kind::Value,&false);
        e.storage().temporary().set(&Kind::Value,&4);
    }
    pub fn extend(e:Env,n:u32) {
        e.storage().temporary().extend_ttl(&Kind::Value,n,800);
    }
    pub fn bounded(e:Env) {
        e.storage().persistent().extend_ttl_with_limits(&Kind::Value,3000,300,500);
    }
    pub fn bump(e:Env) {
        e.storage().instance().extend_ttl(200,1200);
    }
    pub fn stopped(e:Env)->bool {
        e.storage().instance().get(&Kind::Value).unwrap_or_default()
    }
    pub fn toggle(e:Env,paused:bool) {
        e.storage().instance().set(&Kind::Value,&paused);
    }
}"#,
    );
    for rule in [
        "modifies { persistent[Kind::Value], instance[Kind::Value], temporary[Kind::Value] }",
        "ensures { temporary[Kind::Value] == Some(4) }",
        "modifies { e.storage().temporary().extend_ttl(&Kind::Value, n, 800) }",
        "modifies { e.storage().persistent().extend_ttl_with_limits(&Kind::Value, 3000, 300, 500) }",
        "uses { e.storage().instance().extend_ttl(200, 1200) }",
        "ensures { result == old(instance[Kind::Value]).unwrap_or(false) }",
    ] {
        assert!(text.contains(rule), "{text}");
    }
    rejects(&text, "&Kind::Value,n,800", "&Kind::Value,n,801");
    rejects(
        &text,
        "&Kind::Value,3000,300,500",
        "&Kind::Value,3000,301,500",
    );
    rejects(&text, "&Kind::Value,&4", "&Kind::Value,&42");
}

#[test]
fn checked_arithmetic_and_client_forwarding_prove_distinct_local_obligations() {
    let text = port(
        r#"#![no_std]
use soroban_sdk::{contract,contractclient,contractimpl,Address,Env};
#[contractclient(name="RateClient")]
pub trait Rates { fn offer(x:u32,y:u32)->u32; }
#[contract]
pub struct Quote;
#[contractimpl]
impl Quote {
    pub fn sum(a:u32,b:u32)->u32 {
        a.checked_add(b).expect("too large")
    }
    pub fn price(e:Env,vendor:Address,a:u32,b:u32)->u32 {
        let rates=RateClient::new(&e,&vendor);
        rates.offer(&a,&b)
    }
}"#,
    );
    assert!(text.contains("traps_if { a > u32::MAX - b }"));
    assert!(text.contains("calls { RateClient::new(&e, &vendor).offer(&a, &b) }"));
    assert!(text.contains("ensures { result == response(0) }"));
    rejects(&text, "a.checked_add(b)", "a.checked_sub(b)");
    rejects(&text, "rates.offer(&a,&b)", "rates.offer(&b,&a)");
}

#[test]
fn initial_state_and_authorized_upgrades_preserve_the_sdk_interface() {
    let text = port(
        r#"#![no_std]
use soroban_sdk::{contract,contractimpl,contracttype,Address,BytesN,ContractExecutable,Env};
#[contracttype]
pub enum Key { Signer, Price }
#[contract]
pub struct Lifecycle;
#[contractimpl]
impl Lifecycle {
    pub fn __constructor(e:Env, signer:Address, price:u32) {
        e.storage().instance().set(&Key::Signer,&signer);
        e.storage().persistent().set(&Key::Price,&price);
    }
    pub fn price(e:Env)->u32 {
        e.storage().persistent().get(&Key::Price).unwrap()
    }
    pub fn install(e:Env, next:BytesN<32>, other:BytesN<32>, caller:Address) {
        let signer:Address=e.storage().instance().get(&Key::Signer).unwrap();
        signer.require_auth();
        e.deployer().update_current_contract(ContractExecutable::Wasm(next));
    }
}"#,
    );
    let wasm = compile_unverified(&text).unwrap().wasm;
    let api = rattle_soroban::interface(&wasm, "Interface")
        .unwrap()
        .source;
    for signature in [
        "fn __constructor(signer: Address, price: u32)",
        "fn price() -> u32",
        "fn install(next: BytesN<32>, other: BytesN<32>, caller: Address)",
    ] {
        assert!(api.contains(signature), "{api}");
    }
    for rule in [
        "requires { persistent[Key::Price].is_some() }",
        "traps_if { persistent[Key::Price].is_none() }",
        "ensures { result == old(persistent[Key::Price]).unwrap() }",
        "requires_auth { instance[Key::Signer].unwrap() }",
        "uses { e.deployer().update_current_contract(ContractExecutable::Wasm(next)) }",
        "ensures { instance[Key::Signer] == old(instance[Key::Signer]) }",
    ] {
        assert!(text.contains(rule), "{text}");
    }
    rejects(
        &text,
        "get(&Key::Price).unwrap()",
        "get(&Key::Price).unwrap_or(0)",
    );
    rejects(&text, "signer.require_auth();", "caller.require_auth();");
    rejects(&text, "Wasm(next)", "Wasm(other)");
    rejects(
        &text,
        "get(&Key::Signer).unwrap()",
        "get(&Key::Signer).unwrap_or(caller)",
    );
}

#[test]
fn an_upgrade_copies_the_previous_authority_only_into_an_empty_slot() {
    let text = port(
        r#"#![no_std]
use soroban_sdk::{contract,contractimpl,contracttype,Address,Env};
#[contracttype]
pub enum Slot { Previous, Current }
#[contract]
pub struct Roles;
#[contractimpl]
impl Roles {
    pub fn __constructor(e:Env, founder:Address, successor:Address) {
        e.storage().instance().set(&Slot::Previous,&founder);
        e.storage().instance().set(&Slot::Current,&successor);
    }
    pub fn initialize(e:Env, caller:Address) {
        let previous:Address=e.storage().instance().get(&Slot::Previous).unwrap();
        previous.require_auth();
        if !e.storage().instance().has(&Slot::Current) {
            e.storage().instance().set(&Slot::Current,&previous);
        }
    }
}"#,
    );
    for rule in [
        "modifies { instance[Slot::Previous], instance[Slot::Current] }",
        "ensures { instance[Slot::Current] == Some(successor) }",
        "reads { instance[Slot::Previous], instance[Slot::Current] }",
        "modifies { instance[Slot::Current] }",
        "requires { instance[Slot::Previous].is_some() }",
        "traps_if { instance[Slot::Previous].is_none() }",
        "requires_auth { instance[Slot::Previous].unwrap() }",
        "ensures { old(instance[Slot::Current]).is_some() || instance[Slot::Current] == old(instance[Slot::Previous]) }",
        "ensures { old(instance[Slot::Current]).is_none() || instance[Slot::Current] == old(instance[Slot::Current]) }",
    ] { assert!(text.contains(rule),"{text}"); }
    rejects(
        &text,
        "&Slot::Current,&successor",
        "&Slot::Current,&founder",
    );
    rejects(&text, "previous.require_auth();", "caller.require_auth();");
    rejects(
        &text,
        "if !e.storage().instance().has(&Slot::Current)",
        "if true",
    );
    rejects(
        &text,
        "if !e.storage().instance().has(&Slot::Current)",
        "if false",
    );
    rejects(&text, "&Slot::Current,&previous", "&Slot::Current,&caller");
    rejects(
        &text,
        "&Slot::Current,&previous",
        "&Slot::Previous,&previous",
    );
}

#[test]
fn uncertain_effects_remain_visible_for_review() {
    let c = Case::new();
    let source = r#"#![no_std]
use soroban_sdk::{contract,contractimpl,contractevent,contracttype,symbol_short,Address,BytesN,ContractExecutable,Symbol,Env};
const USED:Symbol=symbol_short!("used");
const ADMIN:Symbol=symbol_short!("admin");
#[contracttype]
pub enum Key { Admin, Next }
#[contractevent]
pub struct Noted { pub value:u32 }
#[contract] pub struct Score;
#[contractimpl] impl Score {
    pub fn overwrite(e:Env,n:u32) {
        e.storage().instance().set(&USED,&n);
        e.storage().instance().set(&USED,&0u32);
    }
    pub fn other(e:Env) -> u32 {
        let mut n:u32=e.storage().instance().get(&USED).unwrap_or_default();
        n+=1;
        e.storage().temporary().set(&USED,&n);
        n
    }
    pub fn mismatch(e:Env) -> u32 {
        let mut n:u32=e.storage().instance().get(&USED).unwrap_or_default();
        n+=1;
        e.storage().instance().set(&USED,&n);
        Noted { value: 1 }.publish(&e);
        n
    }
    pub fn reset(e:Env,n:u32) {
        e.storage().instance().set(&USED,&(n+1));
    }
    pub fn install(e:Env, caller:Address, next:BytesN<32>) {
        let signer:Address=e.storage().instance().get(&ADMIN).unwrap();
        caller.require_auth();
        e.deployer().update_current_contract(ContractExecutable::Wasm(next));
    }
    pub fn copy(e:Env) {
        let signer:Address=e.storage().instance().get(&Key::Admin).unwrap();
        signer.require_auth();
        if !e.storage().instance().has(&Key::Next) {
            e.storage().instance().set(&Key::Admin,&signer);
        }
    }
    // A call through a local name is not necessarily a generated client.
    pub fn snapshot(who:Address) -> Address {
        let local=who;
        local.clone()
    }
    pub fn known(e:Env) -> u32 {
        e.storage().instance().get(&USED).unwrap_or_default()
    }
}"#;
    project(&c.0, "review", source);
    let report = run(&c, &[], true);
    assert!(
        report.contains(
            "Add verification rules for overwrite, other, mismatch, reset, install, copy, snapshot"
        ),
        "{report}"
    );
    let text = fs::read_to_string(c.0.join("rattle/review.rt")).unwrap();
    assert_eq!(
        text.matches("// TODO: specify this method").count(),
        7,
        "{text}"
    );
    assert!(text.contains("old(instance[USED]).unwrap_or(0)"));
    assert!(compile(&text, true).is_err());
    assert_eq!(
        compile_unverified(&text).unwrap().wasm,
        compile_unverified(source).unwrap().wasm
    );
}
