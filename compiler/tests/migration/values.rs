//! Migrated SDK suggestions are still ordinary proof clauses. Replay the
//! same Wasm and ensure modified methods fail with the original rules.
use super::*;

fn migrate(src: &str, complete: bool) -> String {
    let c = Case::new();
    project(&c.0, "examples", src);
    let report = run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/examples.rt")).unwrap();
    assert_eq!(fs::read_to_string(c.0.join("src/lib.rs")).unwrap(), src);
    assert_eq!(
        report.contains("Add verification rules"),
        !complete,
        "{report}\n{text}"
    );
    assert_eq!(text.contains("// TODO: specify"), !complete);
    let plain = compile_unverified(src).unwrap();
    assert_eq!(compile_unverified(&text).unwrap().wasm, plain.wasm);
    if complete {
        let checked = compile(&text, true).unwrap();
        assert_eq!(checked.wasm, plain.wasm);
        verify(&plain.wasm, &checked.checks.unwrap().contracts, None).unwrap();
    }
    text
}

fn rejects(text: &str, old: &str, new: &str) {
    let (before, after) = text.rsplit_once(old).unwrap();
    let changed = format!("{before}{new}{after}");
    let compiled = compile(&changed, true).unwrap();
    let err = verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("Verification failed"), "{err}\n{changed}");
}

const RECORD: &str = r#"#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype, symbol_short, Env, Symbol};
const METER: Symbol = symbol_short!("meter");
#[contracttype]
pub struct Meter { pub previous: u32, pub used: u32 }
#[contract]
pub struct Gauge;
#[contractimpl]
impl Gauge {
    pub fn add(host: Env, units: u32) -> u32 {
        let mut row = Self::snapshot(host.clone());
        row.used += units;
        row.previous = units;
        host.storage().persistent().set(&METER, &row);
        row.used
    }
    pub fn snapshot(e: Env) -> Meter {
        e.storage().persistent().get(&METER).unwrap_or(Meter { used: 4, previous: 2 })
    }
}"#;

#[test]
fn record_update_binds_the_getter_default_and_the_entire_stored_value() {
    let text = migrate(RECORD, true);
    for rule in [
        "reads { persistent[METER] }",
        "modifies { persistent[METER] }",
        "requires { persistent[METER].unwrap_or(Meter { used: 4, previous: 2 }).used <= u32::MAX - units }",
        "traps_if { persistent[METER].unwrap_or(Meter { used: 4, previous: 2 }).used > u32::MAX - units }",
        "ensures { persistent[METER] == Some(Meter { used: result, previous: units }) }",
        "ensures { result == old(persistent[METER]).unwrap_or(Meter { used: 4, previous: 2 }) }",
    ] {
        assert!(text.contains(rule), "{text}");
    }
    rejects(&text, "used: 4", "used: 5");
    rejects(&text, "row.previous = units", "row.previous = 0");
    rejects(&text, "row.used += units", "row.used += 1");
}

#[test]
fn ambiguous_getters_and_unrelated_writes_stay_pending() {
    let blind = migrate(
        &RECORD.replace("used: 4", "used: e.ledger().sequence()"),
        false,
    );
    assert_eq!(blind.matches("// TODO: specify").count(), 2);
    let other = migrate(
        &RECORD.replace("persistent().set", "temporary().set"),
        false,
    );
    assert_eq!(other.matches("// TODO: specify").count(), 1);
    assert!(other.contains("ensures { result == old(persistent[METER])"));
}

#[test]
fn updates_do_not_inherit_unrelated_or_effectful_snapshot_rules() {
    for source in [
        RECORD.replace(
            "Self::snapshot(host.clone())",
            "Meter { used: 4, previous: 2 }",
        ),
        RECORD.replace("Self::snapshot", "Gauge::snapshot"),
        RECORD.replace(
            "pub fn snapshot",
            "}\n#[contractimpl] impl Gauge { pub fn snapshot",
        ),
    ] {
        let text = migrate(&source, false);
        assert_eq!(text.matches("// TODO: specify").count(), 1, "{text}");
        assert!(text.contains("ensures { result == old(persistent[METER])"));
        assert!(!text.contains("modifies { persistent[METER] }"));
    }
    let changed = RECORD.replace(
        "e.storage().persistent().get",
        "e.storage().temporary().remove(&METER); e.storage().persistent().get",
    );
    let text = migrate(&changed, false);
    assert_eq!(text.matches("// TODO: specify").count(), 2, "{text}");
    assert!(!text.contains("old(persistent[METER])"));
}

#[test]
fn event_arguments_follow_the_declaration_even_when_the_literal_is_reordered() {
    let text = migrate(
        r#"#![no_std]
use soroban_sdk::{contract, contractimpl, contractevent, Address, Env, Symbol};
#[contractevent]
pub struct Tagged { #[topic] actor: Address, code: Symbol }
#[contract]
pub struct Book;
#[contractimpl]
impl Book {
    pub fn tag(e: Env, signer: Address, delegate: Address, code: Symbol) -> Address {
        signer.require_auth();
        Tagged { code, actor: signer.clone() }.publish(&e);
        signer
    }
}"#,
        true,
    );
    assert!(text.contains("requires_auth { signer }"));
    assert!(text.contains("emits { Tagged(signer, code) }"));
    assert!(text.contains("ensures { result == signer }"));
    rejects(&text, "signer.require_auth()", "delegate.require_auth()");
    rejects(&text, "actor: signer.clone()", "actor: delegate.clone()");
    rejects(&text, "signer\n    }", "delegate\n    }");
}

#[test]
fn scalar_guards_void_and_projected_symbols_have_checked_results() {
    let text = migrate(
        r#"#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype, contracterror, symbol_short, vec, Env, Val, Vec, Symbol};
#[contracttype]
pub struct Row { pub unit: Symbol }
#[contracterror] #[repr(u32)] #[derive(Copy, Clone)]
pub enum Failure { WrongClass=6 }
#[contract]
pub struct Labels;
#[contractimpl]
impl Labels {
    pub fn route(n: u32) -> Result<u32, Failure> {
        if n % 3 == 2 { Ok(n) } else { Err(Failure::WrongClass) }
    }
    pub fn empty() -> Val { Val::default() }
    pub fn choose(ready: bool, n: u32) -> u32 { if ready { 7 } else { n } }
    pub fn closed(ready: bool) -> bool { !ready }
    pub fn labels(e:Env, row: Row, extra: Symbol) -> Vec<Symbol> {
        vec![&e, symbol_short!("Unit"), row.unit, extra]
    }
}"#,
        true,
    );
    for rule in [
        "requires { n % 3 == 2 }",
        "traps_if { n % 3 != 2 }",
        "ensures { result.unwrap() == n }",
        "ensures { result.is_void() }",
        "ensures { result == if ready { 7 } else { n } }",
        "ensures { result == !ready }",
        "ensures { result.len() == 3 }",
        r#"ensures { result.get_unchecked(0) == symbol_short!("Unit") }"#,
        "ensures { result.get_unchecked(1) == row.unit }",
        "ensures { result.get_unchecked(2) == extra }",
    ] {
        assert!(text.contains(rule), "{text}");
    }
    rejects(&text, "n % 3 == 2", "n % 3 != 1");
    rejects(&text, "Err(Failure::WrongClass)", "Ok(n)");
    rejects(&text, "Ok(n)", "Ok(0)");
    rejects(&text, "Val::default()", "Val::from_u32(7).to_val()");
    rejects(&text, "if ready { 7 }", "if ready { 8 }");
    rejects(&text, "!ready", "ready");
    rejects(&text, "row.unit, extra", "extra, row.unit");
}

#[test]
fn a_stored_client_gates_the_instance_counter_and_lifetime_permission() {
    let text = migrate(
        r#"#![no_std]
use soroban_sdk::{contract, contractimpl, contractclient, contracterror, symbol_short, Address, Env, Symbol};
const GATE:Symbol = symbol_short!("gate");
const VALUE:Symbol = symbol_short!("value");
#[contracterror] #[repr(u32)] #[derive(Copy, Clone)]
pub enum Failure { Suspended=3 }
#[contractclient(name="FreezeClient")]
pub trait Access { fn locked(env:Env) -> bool; fn revoked(env:Env) -> bool; }
#[contract]
pub struct Tickets;
#[contractimpl]
impl Tickets {
    pub fn issue(e:Env) -> Result<u32, Failure> {
        let address: Address = e.storage().instance().get(&GATE).unwrap();
        let gate = FreezeClient::new(&e, &address);
        if gate.locked() { return Err(Failure::Suspended); }
        let mut serial:u32 = e.storage().instance().get(&VALUE).unwrap_or(0);
        serial += 3;
        e.storage().instance().set(&VALUE, &serial);
        e.storage().instance().extend_ttl(15, 90);
        Ok(serial)
    }
}"#,
        true,
    );
    for rule in [
        "reads { instance[GATE], instance[VALUE] }",
        "modifies { instance[VALUE] }",
        "calls { FreezeClient::new(&e, &instance[GATE].unwrap()).locked() }",
        "uses { e.storage().instance().extend_ttl(15, 90) }",
        "traps_if { instance[GATE].is_none() || instance[VALUE].unwrap_or(0) > u32::MAX - 3 }",
        "ensures { !response(0) }",
        "ensures { result.unwrap() == old(instance[VALUE]).unwrap_or(0) + 3 }",
        "ensures { instance[VALUE] == Some(result.unwrap()) }",
        "ensures { instance[GATE] == old(instance[GATE]) }",
    ] {
        assert!(text.contains(rule), "{text}");
    }
    rejects(&text, "gate.locked()", "!gate.locked()");
    let mismatched = text.replace("gate.locked()", "gate.revoked()");
    let error = compile(&mismatched, true).err().unwrap();
    assert!(error.contains("missing external response"), "{error}");
    rejects(&text, "serial += 3", "serial += 2");
    rejects(&text, "extend_ttl(15, 90)", "extend_ttl(14, 90)");
}

#[test]
fn optional_sdk_borrows_survive_source_migration_without_changing_the_executable() {
    let src = concat!(
        "#![no_std]\n",
        include_str!("../host/tests/values/optional_inputs/guest.rs")
    );
    let c = Case::new();
    project(&c.0, "optional_inputs", src);
    run(&c, &[], true);
    let text = fs::read_to_string(c.0.join("rattle/optional_inputs.rt")).unwrap();
    assert_eq!(fs::read_to_string(c.0.join("src/lib.rs")).unwrap(), src);
    assert_eq!(
        compile_unverified(&text).unwrap().wasm,
        compile_unverified(src).unwrap().wasm
    );
}
