//! Change just one observation on the Rattle side. Only the named mismatch
//! should make the test pass. A parse error or an unrelated panic fails it.
use super::{artifacts, Pair};
use soroban_sdk::{testutils::Address as _, Address};
use std::fs;

fn changed(name: &'static str, source: &str, before: &str, after: &str) -> Pair {
    assert_eq!(source.matches(before).count(), 1);
    let mutated = source.replace(before, after);
    let other = rattle_soroban::compile_unverified(&mutated).unwrap();
    let rust = fs::read(artifacts().join(format!("rust/reference_{name}.wasm"))).unwrap();
    Pair::from_wasm(name, &rust, &other.wasm)
}

const ACCESS: &str = include_str!("../access/contract.rt");
const JOURNAL: &str = include_str!("../journal/contract.rt");

#[test]
#[should_panic(expected = "the same artifact was supplied twice")]
fn duplicate_guests_are_rejected() {
    let code = fs::read(artifacts().join("rust/reference_journal.wasm")).unwrap();
    Pair::from_wasm("journal", &code, &code);
}

#[test]
#[should_panic(expected = "journal ABI diverged")]
fn exported_name_changed() {
    changed("journal", JOURNAL, "pub fn read(", "pub fn read_other(");
}

#[test]
#[should_panic(expected = "returned different XDR or error")]
fn the_same_state_returns_the_wrong_value() {
    let p = changed(
        "journal",
        JOURNAL,
        "get::<_, Credit>(&TOTAL).unwrap_or(0)",
        "get::<_, Credit>(&TOTAL).unwrap_or(1)",
    );
    p.returns("read", (), 0u32);
}

#[test]
#[should_panic(expected = "returned different XDR or error")]
fn equal_public_error_types_trap_with_different_codes() {
    let p = changed(
        "state",
        include_str!("../state/contract.rt"),
        "if yes { Ok(15) } else { Err(Error::Paused) }",
        "if yes { Ok(15) } else { assert!(yes); Ok(0) }",
    );
    p.rejects("attempt", (false,));
}

#[test]
#[should_panic(expected = "ledger state diverged")]
fn a_different_storage_value_is_caught_even_if_the_return_matches() {
    let p = changed(
        "journal",
        JOURNAL,
        "set(&TOTAL, &total)",
        "set(&TOTAL, &units)",
    );
    // Both calls return the new total and publish the same event. Only the
    // second write differs. Do not treat the first as a live SDK witness.
    for g in [&p.rust, &p.rattle] {
        g.call("credit", &[soroban_sdk::xdr::ScVal::U32(4)])
            .unwrap();
    }
    p.compare("credit", (7u32,)).unwrap();
}

#[test]
#[should_panic(expected = "ledger state diverged")]
fn a_different_lease_is_caught_even_after_code_normalization() {
    let p = changed(
        "leases",
        include_str!("../leases/contract.rt"),
        "extend_ttl_for_code(target, 15000, 32000);",
        "extend_ttl_for_code(target, 15000, 32001);",
    );
    p.returns("code", (&p.rust.address,), ());
}

#[test]
#[should_panic(expected = "event history diverged")]
fn an_event_with_the_wrong_data_is_detected() {
    let p = changed(
        "journal",
        JOURNAL,
        "Credited { units }.publish",
        "Credited { units: 0 }.publish",
    );
    p.compare("credit", (8u32,)).unwrap();
}

#[test]
#[should_panic(expected = "event history diverged")]
fn a_reverted_event_is_checked_even_when_both_calls_trap() {
    let p = changed(
        "access",
        ACCESS,
        "Accepted { units, owner }.publish",
        "Accepted { units: 0, owner }.publish",
    );
    p.env().mock_all_auths();
    p.rattle.env.mock_all_auths();
    p.rejects("cancel", (Address::generate(p.env()), 8u32, true));
}

#[test]
#[should_panic(expected = "authorization trees diverged")]
fn a_different_approved_payload_is_detected_even_in_recording_mode() {
    let p = changed(
        "access",
        ACCESS,
        "owner.require_auth_for_args(vec![&e, units.into_val(&e)]);",
        "owner.require_auth();",
    );
    p.env().mock_all_auths();
    p.rattle.env.mock_all_auths();
    p.returns(
        "authorize",
        (
            Address::generate(p.env()),
            9u32,
            soroban_sdk::Symbol::new(p.env(), "memo"),
        ),
        (),
    );
}

#[test]
#[should_panic(expected = "invocation footprint for state.clear diverged")]
fn absent_keys_still_require_write_access() {
    let p = changed(
        "state",
        include_str!("../state/contract.rt"),
        "s.temporary().remove(&KEY);",
        "if s.temporary().has(&KEY) { s.temporary().remove(&KEY); }",
    );
    p.returns("clear", (), ());
}

#[test]
#[should_panic(expected = "ledger footprint diverged")]
fn reading_a_different_absent_key_changes_the_footprint_but_not_the_value() {
    let p = changed(
        "state",
        include_str!("../state/contract.rt"),
        "s.persistent().has(&KEY)",
        "s.persistent().has(&symbol_short!(\"OTHER\"))",
    );
    p.returns("present", (), (false, false, false));
}

#[test]
#[should_panic(expected = "journal metadata diverged")]
fn a_different_user_description_fails_even_when_the_abi_matches() {
    changed("journal", JOURNAL, "Ledger credits", "Ledger balances");
}

#[test]
#[should_panic(expected = "journal environment diverged")]
fn a_missing_protocol_requirement_fails_before_registration() {
    let rust = fs::read(artifacts().join("rust/reference_journal.wasm")).unwrap();
    let mut rattle = fs::read(artifacts().join("rattle/journal.wasm")).unwrap();
    let name = b"contractenvmetav0";
    let at = rattle.windows(name.len()).position(|x| x == name).unwrap();
    rattle[at + name.len() - 1] = b'1';
    Pair::compare_interfaces("journal", &rust, &rattle);
}

#[test]
#[should_panic(expected = "simulation outcome diverged")]
fn an_untyped_trap_cannot_replace_a_specific_host_failure() {
    let p = changed(
        "literals",
        include_str!("../literals/contract.rt"),
        "pub fn offer(v: Vec<Offer>) -> bool\n        reads { }\n    {",
        "pub fn offer(v: Vec<Offer>) -> bool\n        reads { }\n    { assert!(v.is_empty());",
    );
    let e = p.env();
    let row = soroban_sdk::vec![e, soroban_sdk::Symbol::new(e, "Missing")];
    p.rejects("offer", (soroban_sdk::vec![e, row],));
}

#[test]
#[should_panic(expected = "arithmetic.low (argument 0 = I64(7)) simulation outcome diverged")]
fn an_entry_point_that_ignores_the_argument_tag_is_detected() {
    let mut pair = Pair::new("arithmetic");
    // Substitute just the decoder after the common ABI was checked. A
    // comparison of the original valid call alone would see the same 7.
    let permissive = rattle_soroban::compile_unverified(
        r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, Val};
#[contract]
pub struct Arithmetic;
#[contractimpl]
impl Arithmetic {
    pub fn low(a: Val) -> u32 { 7u32 }
}"#,
    )
    .unwrap();
    pair.rattle = super::Guest::new(&permissive.wasm);
    pair.returns("low", (7u64,), 7u32);
}

#[test]
#[should_panic(expected = "simulated ledger changes diverged")]
fn simulation_checks_pending_writes_even_without_a_signature() {
    // Direct calls both fail before the write. Recording mode proceeds past
    // auth and must see the exact new value, even on the same instance key.
    let p = changed(
        "access",
        ACCESS,
        "set(&TOTAL, &units);\n        e.events()",
        "set(&TOTAL, &0u32);\n        e.events()",
    );
    p.rejects("store", (Address::generate(p.env()), 8u32));
}

#[test]
#[should_panic(expected = "simulated events diverged")]
fn simulation_checks_pending_events_even_without_a_signature() {
    let p = changed(
        "access",
        ACCESS,
        "publish_event(&Accepted { owner, units });",
        "publish_event(&Accepted { owner, units: 0 });",
    );
    p.rejects("store", (Address::generate(p.env()), 8u32));
}

#[test]
#[should_panic(expected = "simulation CPU on Rattle exceeded the Rust guest")]
fn a_slow_failure_cannot_hide_behind_a_correct_error() {
    let p = Pair::new("access");
    let rust = p.rust.simulate(
        &p.rust.address,
        "read",
        &[soroban_sdk::xdr::ScVal::Void],
        None,
    );
    let mut rattle = p.rattle.simulate(
        &p.rattle.address,
        "read",
        &[soroban_sdk::xdr::ScVal::Void],
        None,
    );
    assert!(rust.result.is_err());
    rattle.instructions = rust.instructions + 1;
    super::simulation::compare("read", false, &rattle, &rust);
}
