#![no_std]
use soroban_sdk::{contract, contractimpl, Address, Env};

#[contract]
pub struct Leases;

#[contractimpl]
impl Leases {
    pub fn both(e: Env, target: Address) {
        e.deployer().extend_ttl(target, 15000, 30000);
    }

    pub fn instance(e: Env, target: Address) {
        e.deployer()
            .extend_ttl_for_contract_instance(target, 15000, 31000);
    }

    pub fn code(e: Env, target: Address) {
        e.deployer().extend_ttl_for_code(target, 15000, 32000);
    }

    pub fn limit(e: Env, target: Address) {
        e.deployer()
            .extend_ttl_with_limits(target, 60000, 100, 20000);
    }

    pub fn limit_instance(e: Env, target: Address) {
        e.deployer()
            .extend_ttl_for_contract_instance_with_limits(target, 60000, 100, 24000);
    }

    pub fn limit_code(e: Env, target: Address) {
        e.deployer()
            .extend_ttl_for_code_with_limits(target, 60000, 100, 26000);
    }
}
