use super::Pair;
use soroban_sdk::{
    testutils::{Address as _, Deployer as _},
    Address,
};

fn ttls(p: &Pair) -> (u32, u32) {
    let d = p.env().deployer();
    (
        d.get_contract_instance_ttl(&p.rust.address),
        d.get_contract_code_ttl(&p.rust.address),
    )
}

#[test]
fn extending_both_entries_sets_their_absolute_lifetime() {
    let p = Pair::new("leases");
    p.returns("both", (&p.rust.address,), ());
    assert_eq!(ttls(&p), (30000, 30000));
}

#[test]
fn instance_extension_leaves_code_unchanged() {
    let p = Pair::new("leases");
    let initial = ttls(&p);
    p.returns("instance", (&p.rust.address,), ());
    assert_eq!(ttls(&p), (31000, initial.1));
}

#[test]
fn code_extension_leaves_instance_unchanged() {
    let p = Pair::new("leases");
    let initial = ttls(&p);
    p.returns("code", (&p.rust.address,), ());
    assert_eq!(ttls(&p), (initial.0, 32000));
}

#[test]
fn bounded_extension_limits_growth_of_both_entries() {
    let p = Pair::new("leases");
    let (instance, code) = ttls(&p);
    p.returns("limit", (&p.rust.address,), ());
    assert_eq!(ttls(&p), (instance + 20000, code + 20000));
}

#[test]
fn bounded_extension_of_instance_keeps_code_lifetime_unchanged() {
    let p = Pair::new("leases");
    let (instance, code) = ttls(&p);
    p.returns("limit_instance", (&p.rust.address,), ());
    assert_eq!(ttls(&p), (instance + 24000, code));
}

#[test]
fn bounded_extension_of_code_keeps_instance_lifetime_unchanged() {
    let p = Pair::new("leases");
    let (instance, code) = ttls(&p);
    p.returns("limit_code", (&p.rust.address,), ());
    assert_eq!(ttls(&p), (instance, code + 26000));
}

#[test]
fn a_missing_contract_cannot_be_extended() {
    let p = Pair::new("leases");
    p.rejects("both", (Address::generate(p.env()),));
}

#[test]
fn repeated_extensions_saturate_without_reducing_ttl() {
    let p = Pair::new("leases");
    for _ in 0..4 {
        p.returns("limit", (&p.rust.address,), ());
    }
    assert_eq!(ttls(&p), (60000, 60000));
    p.returns("both", (&p.rust.address,), ());
    assert_eq!(ttls(&p), (60000, 60000));
}
