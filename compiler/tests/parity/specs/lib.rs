#![no_std]
use soroban_sdk::{
    auth::{
        Context, ContractContext, CreateContractHostFnContext,
        CreateContractWithConstructorHostFnContext, InvokerContractAuthEntry,
        SubContractInvocation,
    },
    token::{StellarAssetFnSpec, TokenFnSpec},
    ContractExecutable, ContractExecutableRef, Executable,
};
use soroban_sdk::{contract, contractimpl, Bytes, Env};

#[contract]
pub struct Specifications;

#[contractimpl]
impl Specifications {
    pub fn context(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Context::spec_xdr())
    }

    pub fn contract_context(e: Env) -> Bytes {
        Bytes::from_slice(&e, &ContractContext::spec_xdr())
    }

    pub fn contract_executable(e: Env) -> Bytes {
        Bytes::from_slice(&e, &ContractExecutable::spec_xdr())
    }

    pub fn executable_ref(e: Env) -> Bytes {
        Bytes::from_slice(&e, &ContractExecutableRef::spec_xdr())
    }

    pub fn creation(e: Env) -> Bytes {
        Bytes::from_slice(&e, &CreateContractHostFnContext::spec_xdr())
    }

    pub fn creation_with_args(e: Env) -> Bytes {
        Bytes::from_slice(&e, &CreateContractWithConstructorHostFnContext::spec_xdr())
    }

    pub fn executable(e: Env) -> Bytes {
        Bytes::from_slice(&e, &Executable::spec_xdr())
    }

    pub fn invocation(e: Env) -> Bytes {
        Bytes::from_slice(&e, &InvokerContractAuthEntry::spec_xdr())
    }

    pub fn asset_admin(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_admin())
    }

    pub fn asset_allowance(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_allowance())
    }

    pub fn asset_approve(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_approve())
    }

    pub fn asset_authorized(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_authorized())
    }

    pub fn asset_balance(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_balance())
    }

    pub fn asset_burn(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_burn())
    }

    pub fn asset_burn_from(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_burn_from())
    }

    pub fn asset_clawback(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_clawback())
    }

    pub fn asset_decimals(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_decimals())
    }

    pub fn asset_mint(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_mint())
    }

    pub fn asset_name(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_name())
    }

    pub fn asset_set_admin(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_set_admin())
    }

    pub fn asset_set_authorized(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_set_authorized())
    }

    pub fn asset_symbol(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_symbol())
    }

    pub fn asset_transfer(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_transfer())
    }

    pub fn asset_transfer_from(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_transfer_from())
    }

    pub fn asset_trust(e: Env) -> Bytes {
        Bytes::from_slice(&e, &StellarAssetFnSpec::spec_xdr_trust())
    }

    pub fn nested_call(e: Env) -> Bytes {
        Bytes::from_slice(&e, &SubContractInvocation::spec_xdr())
    }

    pub fn token_allowance(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_allowance())
    }

    pub fn token_approve(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_approve())
    }

    pub fn token_balance(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_balance())
    }

    pub fn token_burn(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_burn())
    }

    pub fn token_burn_from(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_burn_from())
    }

    pub fn token_decimals(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_decimals())
    }

    pub fn token_name(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_name())
    }

    pub fn token_symbol(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_symbol())
    }

    pub fn token_transfer(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_transfer())
    }

    pub fn token_transfer_from(e: Env) -> Bytes {
        Bytes::from_slice(&e, &TokenFnSpec::spec_xdr_transfer_from())
    }
}
