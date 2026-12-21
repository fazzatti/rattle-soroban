#![no_std]
use soroban_sdk::{contract, contractimpl, Address, Env, MuxedAddress, String, Val};

#[contract]
pub struct Routing;

#[contractimpl]
impl Routing {
    pub fn constant(e: Env) -> (Address, MuxedAddress) {
        let a = Address::from_str(
            &e,
            "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
        );
        let b = MuxedAddress::from_str(
            &e,
            "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
        );
        (a, b)
    }

    pub fn parse(s: String) -> (Address, Address) {
        (
            Address::from_string(&s),
            Address::from_string_bytes(&s.to_bytes()),
        )
    }

    pub fn route(s: String) -> (MuxedAddress, MuxedAddress) {
        (
            MuxedAddress::from_string(&s),
            MuxedAddress::from_string_bytes(&s.to_bytes()),
        )
    }

    pub fn address(a: Address) -> (String, Val, Val, Address) {
        (
            a.to_string(),
            *a.as_val(),
            a.to_val(),
            a.env().current_contract_address(),
        )
    }

    pub fn inspect(to: MuxedAddress) -> (Address, Option<u64>, String, Val, Val, u32) {
        (
            to.address(),
            to.id(),
            to.to_strkey(),
            *to.as_val(),
            to.to_val(),
            to.env().ledger().sequence(),
        )
    }

    pub fn present(a: Address) -> (bool, bool) {
        (a.exists(), a.executable().is_some())
    }
}
