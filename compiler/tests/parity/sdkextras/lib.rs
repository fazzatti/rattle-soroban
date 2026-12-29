#![no_std]
use soroban_sdk::{
    address_payload::AddressPayload, contract, contractimpl, Address, BytesN, Env, Symbol, Vec,
    U256,
};

#[contract]
pub struct SdkExtras;

#[contractimpl]
impl SdkExtras {
    pub fn parts(address: Address) -> Option<(bool, BytesN<32>)> {
        match address.to_payload()? {
            AddressPayload::AccountIdPublicKeyEd25519(key) => Some((true, key)),
            AddressPayload::ContractIdHash(hash) => Some((false, hash)),
        }
    }

    pub fn identity(e: Env, address: Address) -> Option<Address> {
        let value = AddressPayload::from_address(&address)?;
        Some(value.to_address(&e))
    }

    pub fn assemble(e: Env, account: bool, bytes: BytesN<32>) -> Address {
        let part: AddressPayload = if account {
            AddressPayload::AccountIdPublicKeyEd25519(bytes)
        } else {
            AddressPayload::ContractIdHash(bytes)
        };
        Address::from_payload(&e, part)
    }

    pub fn k256(e: Env, digest: BytesN<32>, signature: BytesN<64>, recovery: u32) -> BytesN<65> {
        let service = e.crypto_hazmat();
        service.secp256k1_recover(&digest, &signature, recovery)
    }

    pub fn p256(e: Env, key: BytesN<65>, digest: BytesN<32>, signature: BytesN<64>) {
        e.crypto_hazmat()
            .secp256r1_verify(&key, &digest, &signature);
    }

    pub fn matrix(
        e: Env,
        input: Vec<U256>,
        field: Symbol,
        full: u32,
        partial: u32,
        mds: Vec<Vec<U256>>,
        rc: Vec<Vec<U256>>,
    ) -> Vec<U256> {
        e.crypto_hazmat()
            .poseidon_permutation(&input, field, 3, 5, full, partial, &mds, &rc)
    }

    pub fn diagonal(
        e: Env,
        input: Vec<U256>,
        field: Symbol,
        full: u32,
        partial: u32,
        diag: Vec<U256>,
        rc: Vec<Vec<U256>>,
    ) -> Vec<U256> {
        e.crypto_hazmat()
            .poseidon2_permutation(&input, field, 3, 5, full, partial, &diag, &rc)
    }

    pub fn service(e: Env) -> u32 {
        e.crypto_hazmat().env().ledger().sequence()
    }
}
