#![no_std]
use soroban_sdk::{
    auth::{ContractContext, InvokerContractAuthEntry, SubContractInvocation},
    contract, contractimpl, symbol_short, vec, Address, Env, IntoVal, Val, Vec,
};

#[contract]
pub struct Nested;

#[contractimpl]
impl Nested {
    pub fn run(e: Env, bridge: Address, target: Address, allowed: u32, actual: u32) {
        let owner = Env::current_contract_address(&e);
        let method = symbol_short!("store");
        let context = ContractContext {
            contract: target.clone(),
            fn_name: method.clone(),
            args: vec![&e, owner.clone().into_val(&e), allowed.into_val(&e)],
        };
        let invocation = SubContractInvocation {
            context,
            sub_invocations: Vec::new(&e),
        };
        let entry = InvokerContractAuthEntry::Contract(invocation);
        Env::authorize_as_current_contract(&e, vec![&e, entry]);
        let payload: Vec<Val> = vec![&e, owner.into_val(&e), actual.into_val(&e)];
        let args = vec![
            &e,
            target.into_val(&e),
            method.into_val(&e),
            payload.into_val(&e),
        ];
        e.invoke_contract::<()>(&bridge, &symbol_short!("relay"), args);
    }
}
