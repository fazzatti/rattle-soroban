//! Require successful returns from both the generated Rattle adapter and its
//! real OpenZeppelin target. Registration alone is not a runtime check.
use super::{adapter, reference};
use soroban_sdk::{
    xdr::{ContractEventBody, ContractEventType, ContractId, ScAddress, ScVal},
    Address, ConstructorArgs, Env, IntoVal, Symbol, TryFromVal, Val, Vec,
};
use std::{env, fs, path::PathBuf};

pub(super) fn returned(
    e: &Env,
    name: &str,
    client: &Address,
    target: &Address,
    method: &str,
) -> (ContractId, ContractId) {
    let ScAddress::Contract(client) = ScAddress::from(client) else {
        unreachable!()
    };
    let ScAddress::Contract(target) = ScAddress::from(target) else {
        unreachable!()
    };
    assert_ne!(target, client);
    let mut entered = false;
    let mut forwarded = false;
    let mut target_result = None;
    let mut returned = false;
    for trace in e.host().get_diagnostic_events().unwrap().0 {
        if trace.failed_call || trace.event.type_ != ContractEventType::Diagnostic {
            continue;
        }
        let ContractEventBody::V0(body) = trace.event.body;
        let id = trace.event.contract_id.as_ref();
        if let [ScVal::Symbol(kind), ScVal::Bytes(callee), ScVal::Symbol(function)] =
            body.topics.as_slice()
        {
            if kind.0.as_slice() == b"fn_call" && function.0.as_slice() == method.as_bytes() {
                if id.is_none() && callee.0.as_slice() == client.0.as_slice() {
                    entered = true;
                    forwarded = false;
                    target_result = None;
                    returned = false;
                } else if entered
                    && id == Some(&client)
                    && callee.0.as_slice() == target.0.as_slice()
                {
                    forwarded = true;
                }
            }
            continue;
        }
        let [ScVal::Symbol(kind), ScVal::Symbol(function)] = body.topics.as_slice() else {
            continue;
        };
        if kind.0.as_slice() == b"fn_return" && function.0.as_slice() == method.as_bytes() {
            if id == Some(&target) && forwarded {
                target_result = Some(body.data);
            } else if id == Some(&client) {
                returned = target_result.as_ref() == Some(&body.data);
                entered = false;
            }
        }
    }
    assert!(
        returned,
        "missing successful nested return from {name}.{method}"
    );
    (client, target)
}

pub(super) fn receipt(e: &Env, name: &str, client: &Address, target: &Address, method: &str) {
    let (client, target) = returned(e, name, client, target, method);
    super::dispatch::compare(e, name, &client, &target);
    if let Some(dir) = env::var_os("RATTLE_OZ_COVERAGE") {
        fs::write(PathBuf::from(dir).join(name), method).unwrap();
    }
}

pub(super) struct Proxy<'a> {
    e: &'a Env,
    name: &'static str,
    client: Address,
    pub(super) target: Address,
}

impl<'a> Proxy<'a> {
    pub(super) fn new(e: &'a Env, name: &'static str, args: impl ConstructorArgs) -> Self {
        let target = e.register(reference(name).as_slice(), args);
        Self::for_target(e, name, &target)
    }

    pub(super) fn for_target(e: &'a Env, name: &'static str, target: &Address) -> Self {
        Self {
            e,
            name,
            client: adapter(e, name, target),
            target: target.clone(),
        }
    }

    pub(super) fn invoke<T: TryFromVal<Env, Val>>(
        &self,
        method: &str,
        args: impl IntoVal<Env, Vec<Val>>,
    ) -> T {
        let result = self.e.invoke_contract(
            &self.client,
            &Symbol::new(self.e, method),
            args.into_val(self.e),
        );
        receipt(self.e, self.name, &self.client, &self.target, method);
        result
    }
}

pub(super) fn setup() -> Env {
    let e = super::environment();
    e.mock_all_auths_allowing_non_root_auth();
    e
}
