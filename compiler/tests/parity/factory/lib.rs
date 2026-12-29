#![no_std]
use soroban_sdk::{
    contract, contractimpl, Address, Bytes, BytesN, ContractExecutable, ContractExecutableRef, Env,
    String,
};

use soroban_sdk::{contractargs, Vec};

#[contractargs(name = "MemberArgs")]
pub trait Member {
    fn __constructor(e: Env, admin: Address);
}

#[contract]
pub struct Factory;

#[contractimpl]
impl Factory {
    pub fn publish(e: Env, wasm: Bytes) -> BytesN<32> {
        e.deployer().upload_contract_wasm(wasm)
    }

    pub fn predict(e: Env, salt: BytesN<32>) -> (Address, Address) {
        let d = e.deployer();
        let source = d.env().current_contract_address();
        let first = d.with_current_contract(salt.clone());
        let second = d.with_address(source, salt);
        (first.deployed_address(), second.deployed_address())
    }

    pub fn create(e: Env, salt: BytesN<32>, hash: BytesN<32>) -> Address {
        e.deployer()
            .with_current_contract(salt)
            .deploy_contract::<()>(ContractExecutable::Wasm(hash), ())
    }

    pub fn asset(e: Env, asset: Bytes) -> (Address, Address) {
        let d = e.deployer().with_stellar_asset(asset);
        (d.deployed_address(), d.deploy())
    }

    pub fn set(e: Env, tag: String, hash: BytesN<32>) {
        let refs = e.executable_refs();
        refs.set(&tag, &hash);
        refs.extend_ttl(&tag, 15000, 20000);
    }

    pub fn info(e: Env, tag: String) -> (bool, Option<BytesN<32>>, u32) {
        let refs = e.executable_refs();
        (
            refs.has(&tag),
            refs.get(&tag),
            refs.env().ledger().sequence(),
        )
    }

    pub fn renew(e: Env, tag: String) {
        e.executable_refs()
            .extend_ttl_with_limits(&tag, 50000, 100, 15000);
    }

    pub fn subscribe(e: Env, tag: String, salt: BytesN<32>) -> Address {
        let owner = e.current_contract_address();
        let d = e.deployer().with_address(owner.clone(), salt);
        d.deploy_contract(
            ContractExecutable::ExternalRef(ContractExecutableRef { owner, tag }),
            (),
        )
    }

    pub fn replace(e: Env, hash: BytesN<32>) {
        e.deployer()
            .update_current_contract(ContractExecutable::Wasm(hash));
    }

    pub fn bootstrap(e: Env, salt: BytesN<32>, hash: BytesN<32>, admin: Address) -> Address {
        let args = MemberArgs::__constructor(&admin);
        e.deployer()
            .with_current_contract(salt)
            .deploy_contract(ContractExecutable::Wasm(hash), args)
    }

    pub fn install(e: Env, salt: BytesN<32>, code: ContractExecutable, admin: Address) -> Address {
        let args = (admin,);
        e.deployer()
            .with_current_contract(salt)
            .deploy_contract(code, args)
    }

    pub fn create_many(e: Env, salt: BytesN<32>, hash: BytesN<32>, args: Vec<Address>) -> Address {
        let code = ContractExecutable::Wasm(hash);
        e.deployer()
            .with_current_contract(salt)
            .deploy_contract(code, args)
    }

    pub fn bind(e: Env, salt: BytesN<32>, tag: String) -> Address {
        let reference = ContractExecutableRef {
            owner: e.current_contract_address(),
            tag,
        };
        e.deployer()
            .with_current_contract(salt)
            .deploy_contract(ContractExecutable::ExternalRef(reference), ())
    }

    pub fn upgrade(e: Env, code: ContractExecutable) {
        e.deployer().update_current_contract(code);
    }
}
