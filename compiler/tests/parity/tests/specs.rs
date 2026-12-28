//! Compare the complete unprocessed SDK spec, including path names and docs.
use super::Pair;
use soroban_sdk::Bytes;
use soroban_sdk::{
    auth::{
        Context, ContractContext, CreateContractHostFnContext,
        CreateContractWithConstructorHostFnContext, InvokerContractAuthEntry,
        SubContractInvocation,
    },
    token::{StellarAssetFnSpec, TokenFnSpec},
    ContractExecutable, ContractExecutableRef, Executable,
};

#[test]
fn public_entry_specs_match_the_sdk_byte_for_byte() {
    let pair = Pair::new("specs");
    let check = |name, bytes: &[u8]| {
        pair.returns(name, (), Bytes::from_slice(pair.env(), bytes));
    };
    check("context", &Context::spec_xdr());
    check("contract_context", &ContractContext::spec_xdr());
    check("contract_executable", &ContractExecutable::spec_xdr());
    check("executable_ref", &ContractExecutableRef::spec_xdr());
    check("creation", &CreateContractHostFnContext::spec_xdr());
    check(
        "creation_with_args",
        &CreateContractWithConstructorHostFnContext::spec_xdr(),
    );
    check("executable", &Executable::spec_xdr());
    check("invocation", &InvokerContractAuthEntry::spec_xdr());
    check("asset_admin", &StellarAssetFnSpec::spec_xdr_admin());
    check("asset_allowance", &StellarAssetFnSpec::spec_xdr_allowance());
    check("asset_approve", &StellarAssetFnSpec::spec_xdr_approve());
    check(
        "asset_authorized",
        &StellarAssetFnSpec::spec_xdr_authorized(),
    );
    check("asset_balance", &StellarAssetFnSpec::spec_xdr_balance());
    check("asset_burn", &StellarAssetFnSpec::spec_xdr_burn());
    check("asset_burn_from", &StellarAssetFnSpec::spec_xdr_burn_from());
    check("asset_clawback", &StellarAssetFnSpec::spec_xdr_clawback());
    check("asset_decimals", &StellarAssetFnSpec::spec_xdr_decimals());
    check("asset_mint", &StellarAssetFnSpec::spec_xdr_mint());
    check("asset_name", &StellarAssetFnSpec::spec_xdr_name());
    check("asset_set_admin", &StellarAssetFnSpec::spec_xdr_set_admin());
    check(
        "asset_set_authorized",
        &StellarAssetFnSpec::spec_xdr_set_authorized(),
    );
    check("asset_symbol", &StellarAssetFnSpec::spec_xdr_symbol());
    check("asset_transfer", &StellarAssetFnSpec::spec_xdr_transfer());
    check(
        "asset_transfer_from",
        &StellarAssetFnSpec::spec_xdr_transfer_from(),
    );
    check("asset_trust", &StellarAssetFnSpec::spec_xdr_trust());
    check("nested_call", &SubContractInvocation::spec_xdr());
    check("token_allowance", &TokenFnSpec::spec_xdr_allowance());
    check("token_approve", &TokenFnSpec::spec_xdr_approve());
    check("token_balance", &TokenFnSpec::spec_xdr_balance());
    check("token_burn", &TokenFnSpec::spec_xdr_burn());
    check("token_burn_from", &TokenFnSpec::spec_xdr_burn_from());
    check("token_decimals", &TokenFnSpec::spec_xdr_decimals());
    check("token_name", &TokenFnSpec::spec_xdr_name());
    check("token_symbol", &TokenFnSpec::spec_xdr_symbol());
    check("token_transfer", &TokenFnSpec::spec_xdr_transfer());
    check(
        "token_transfer_from",
        &TokenFnSpec::spec_xdr_transfer_from(),
    );
}
