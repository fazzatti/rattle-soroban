//! Protocol 30 routes these two imports through __check_auth. Use an actual
//! AddressWithDelegates authorization entry and two guest accounts. No
//! authorization recording or pre-approved mock invocations enter this path.
use crate::{observed, Guest};
#[path = "../../delegation.rs"]
mod delegation;
use delegation::Signatures;
use rattle_soroban::{compile, verifier::verify};
use soroban_sdk::{
    testutils::Address as _,
    xdr::{
        InvokeContractArgs, ScAddress, ScVal, SorobanAuthorizationEntry, SorobanAuthorizedFunction,
        SorobanAuthorizedInvocation, SorobanCredentials,
    },
    Address, BytesN, Error, IntoVal, Symbol, TryFromVal,
};

fn verified(src: &str) -> Vec<u8> {
    let item = compile(src, true).unwrap();
    verify(&item.wasm, &item.checks.unwrap().contracts, None).unwrap();
    item.wasm
}

struct Approval {
    account: Address,
    delegate: Address,
    entry: SorobanAuthorizationEntry,
}

fn approval(g: &Guest, target: &Address, action: &Symbol) -> Approval {
    let e = &g.env;
    let delegate = delegation::delegate(e, &verified(include_str!("../../../fixtures/account.rt")));
    let account = e.register(
        verified(include_str!("../../../fixtures/delegated_account.rt")).as_slice(),
        (&delegate, target, action),
    );
    let root = SorobanAuthorizedInvocation {
        function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
            contract_address: ScAddress::from(&g.id),
            function_name: g
                .method("require_auth")
                .to_string()
                .as_str()
                .try_into()
                .unwrap(),
            args: vec![ScVal::Address(ScAddress::from(&account))]
                .try_into()
                .unwrap(),
        }),
        sub_invocations: Default::default(),
    };
    let entry = delegation::signed(e, &account, &delegate, root, 100);
    Approval {
        account,
        delegate,
        entry,
    }
}

#[test]
fn the_two_signer_delegate_approves_only_the_bound_invocation() {
    let g = Guest::new();
    let a = approval(&g, &g.id, &g.method("require_auth"));
    assert_ne!(a.account, a.delegate);
    g.env.set_auths(&[a.entry]);
    g.call::<()>("require_auth", (&a.account,));
    assert_eq!(g.env.auths()[0].0, a.account);
    observed("get_delegated_signers_for_current_auth_check");
    observed("delegate_account_auth");
}

#[test]
fn a_valid_signature_for_a_different_target_cannot_expand_the_account_policy() {
    let g = Guest::new();
    let a = approval(&g, &Address::generate(&g.env), &g.method("require_auth"));
    g.env.set_auths(&[a.entry]);
    assert!(g
        .env
        .try_invoke_contract::<(), Error>(
            &g.id,
            &g.method("require_auth"),
            (&a.account,).into_val(&g.env)
        )
        .is_err());
}

#[test]
fn a_missing_delegate_signature_cannot_authorize_the_account() {
    let g = Guest::new();
    let mut a = approval(&g, &g.id, &g.method("require_auth"));
    let SorobanCredentials::AddressWithDelegates(ref mut c) = a.entry.credentials else {
        unreachable!()
    };
    c.delegates = Default::default();
    g.env.set_auths(&[a.entry]);
    assert!(g
        .env
        .try_invoke_contract::<(), Error>(
            &g.id,
            &g.method("require_auth"),
            (&a.account,).into_val(&g.env)
        )
        .is_err());
}

#[test]
fn a_delegate_with_an_invalid_second_signature_is_rejected() {
    let g = Guest::new();
    let mut a = approval(&g, &g.id, &g.method("require_auth"));
    let SorobanCredentials::AddressWithDelegates(ref mut c) = a.entry.credentials else {
        unreachable!()
    };
    let mut signer = c.delegates[0].clone();
    let mut sigs = Signatures::try_from_val(&g.env, &signer.signature).unwrap();
    sigs.second = BytesN::from_array(&g.env, &[0; 64]);
    signer.signature = sigs.try_into().unwrap();
    c.delegates = vec![signer].try_into().unwrap();
    g.env.set_auths(&[a.entry]);
    assert!(g
        .env
        .try_invoke_contract::<(), Error>(
            &g.id,
            &g.method("require_auth"),
            (&a.account,).into_val(&g.env)
        )
        .is_err());
}
