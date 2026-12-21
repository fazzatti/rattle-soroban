use super::Pair;
use soroban_sdk::{
    testutils::{Address as _, MuxedAddress as _},
    Address, MuxedAddress, String,
};

const ZERO: &str = "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF";

#[test]
fn parses_a_literal_account_into_both_address_types() {
    let p = Pair::new("routing");
    let a = Address::from_str(p.env(), ZERO);
    p.returns("constant", (), (a.clone(), a));
}

#[test]
fn account_and_contract_strkeys_round_trip_from_text_and_bytes() {
    let p = Pair::new("routing");
    let a = Address::from_str(p.env(), ZERO);
    p.returns("parse", (a.to_string(),), (a.clone(), a));
    let c = p.rust.address.clone();
    p.returns("parse", (c.to_string(),), (c.clone(), c));
}

#[test]
fn rejects_invalid_strkeys() {
    let p = Pair::new("routing");
    p.rejects("parse", (String::from_str(p.env(), "nope"),));
}

#[test]
fn ordinary_address_parser_rejects_a_muxed_strkey() {
    let p = Pair::new("routing");
    let dest = MuxedAddress::new(Address::from_str(p.env(), ZERO), 9);
    p.rejects("parse", (dest.to_strkey(),));
}

#[test]
fn multiplexed_strkeys_round_trip_account_and_contract_identifiers() {
    let p = Pair::new("routing");
    let to = MuxedAddress::new(Address::from_str(p.env(), ZERO), 7);
    p.returns("route", (to.to_strkey(),), (to.clone(), to));
    let to = MuxedAddress::new(&p.rust.address, u64::MAX);
    p.returns("route", (to.to_strkey(),), (to.clone(), to));
}

#[test]
fn value_views_and_contract_address_use_the_calling_environment() {
    let p = Pair::new("routing");
    let a = Address::generate(p.env());
    p.returns(
        "address",
        (a.clone(),),
        (a.to_string(), a.clone(), a, p.rust.address.clone()),
    );
}

#[test]
fn plain_destination_has_no_multiplexing_identifier() {
    let p = Pair::new("routing");
    let a = p.rust.address.clone();
    p.returns(
        "inspect",
        (a.clone(),),
        (a.clone(), None::<u64>, a.to_string(), a.clone(), a, 100u32),
    );
}

#[test]
fn zero_identifier_is_distinct_from_a_plain_destination() {
    let p = Pair::new("routing");
    let a = Address::from_str(p.env(), ZERO);
    let to = MuxedAddress::new(&a, 0);
    p.returns(
        "inspect",
        (to.clone(),),
        (a, Some(0u64), to.to_strkey(), to.clone(), to, 100u32),
    );
}

#[test]
fn maximum_identifier_survives_muxed_contract_conversion() {
    let p = Pair::new("routing");
    let a = p.rust.address.clone();
    let to = MuxedAddress::new(&a, u64::MAX);
    p.returns(
        "inspect",
        (to.clone(),),
        (a, Some(u64::MAX), to.to_strkey(), to.clone(), to, 100u32),
    );
}

#[test]
fn only_registered_addresses_have_executable_information() {
    let p = Pair::new("routing");
    p.returns("present", (p.rust.address.clone(),), (true, true));
    p.returns("present", (Address::generate(p.env()),), (false, false));
    p.returns(
        "present",
        (Address::from_str(p.env(), ZERO),),
        (false, false),
    );
}
