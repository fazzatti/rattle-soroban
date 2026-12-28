//! Exercise the vault with the actual participation token and its policy.
//! Each host runs all three programs from its own side of the comparison.
use super::{bytes, example, local, Address, Env, Guest, Pair, String};
use soroban_sdk::{
    testutils::{Address as _, AuthorizedFunction, AuthorizedInvocation},
    xdr::{ContractEventBody, ScAddress, ScVal},
    Error, IntoVal, Symbol, Val, Vec,
};

fn invocation(
    target: &Address,
    method: &str,
    args: impl IntoVal<Env, Vec<Val>>,
    children: std::vec::Vec<AuthorizedInvocation>,
) -> AuthorizedInvocation {
    let e = target.env();
    AuthorizedInvocation {
        function: AuthorizedFunction::Contract((
            target.clone(),
            Symbol::new(e, method),
            args.into_val(e),
        )),
        sub_invocations: children,
    }
}

// Pair compares all event data. Also pin the issuers and publication order
// independently of either implementation.
fn events(vault: &Pair, expected: &[(&Address, &str)]) {
    let recorded = vault.rust.state().events;
    assert_eq!(recorded.0.len(), expected.len());
    for (trace, &(issuer, topic)) in recorded.0.iter().zip(expected) {
        assert!(!trace.failed_call);
        assert_eq!(
            trace.event.contract_id.clone().map(ScAddress::Contract),
            Some(ScAddress::from(issuer))
        );
        let ContractEventBody::V0(body) = &trace.event.body;
        let Some(ScVal::Symbol(name)) = body.topics.first() else {
            panic!("missing event topic");
        };
        assert_eq!(name.0.as_slice(), topic.as_bytes());
    }
}

fn denied(vault: &Pair, method: &str, args: (i128, &Address, &Address, &Address), code: u32) {
    let guests = [&vault.rust, &vault.rattle];
    let ledgers = guests.map(|guest| guest.state().ledger);
    assert_eq!(
        vault.compare(method, args),
        Err(Error::from_contract_error(code))
    );
    for (guest, before) in guests.into_iter().zip(ledgers) {
        let after = guest.state();
        assert_eq!(after.ledger, before, "{method} changed the ledger");
        assert!(after.events.0.iter().all(|trace| trace.failed_call));
    }
}

#[test]
fn both_the_pool_and_the_redeeming_holder_need_eligible_identities() {
    let token_code = bytes("rwa");
    let policy_code = bytes("policy");
    let (vault, [admin, issuer, alice, bob, asset, verifier]) =
        example("vault", |g, wasm, side| {
            let e = g.env.clone();
            let accounts = std::array::from_fn(|_| Address::generate(&e));
            let [admin, issuer, _, _, asset, verifier] = &accounts;
            g.register(verifier, &policy_code[side], (admin, issuer));
            let name = String::from_str(&e, "Testnet Participation Unit");
            let symbol = String::from_str(&e, "TPU");
            g.register(
                asset,
                &token_code[side],
                (name, symbol, admin, issuer, verifier, verifier),
            );
            let name = String::from_str(&e, "Testnet Vault Share");
            let symbol = String::from_str(&e, "TVS");
            g.register(&g.address.clone(), wasm, (name, symbol, asset, 0u32));
            accounts
        });
    // Change only the call target. All subsequent calls must see the same
    // vault, token and policy ledgers, including each other's failed calls.
    let companion = |name, address: &Address, reference: &[u8]| {
        let target = |guest: &Guest| {
            let mut peer = guest.clone();
            peer.address = local(guest, address);
            peer
        };
        Pair::registered(name, reference, target(&vault.rust), target(&vault.rattle))
    };
    let token = companion("rwa", &asset, &token_code[0]);
    let policy = companion("policy", &verifier, &policy_code[0]);
    let pool = &vault.rust.address;
    policy.returns("bind_token", (&asset, &admin), ());
    policy.returns("set_eligibility", (&alice, 1u32, 2_000u64), ());
    token.returns("mint", (&alice, 100_000_000i128, &issuer), ());
    vault.returns("query_asset", (), &asset);

    // An unregistered pool fails the token's receiver check (Expired).
    let amount = 20_000_000i128;
    let deposit = (amount, &alice, &alice, &alice);
    denied(&vault, "deposit", deposit, 3);
    token.returns("balance", (&alice,), 100_000_000i128);
    vault.returns("total_supply", (), 0i128);
    vault.returns("total_assets", (), 0i128);

    policy.returns("set_eligibility", (pool, 1u32, 2_000u64), ());
    vault.returns("deposit", deposit, amount);
    let debit = invocation(&asset, "transfer", (&alice, pool, amount), vec![]);
    assert_eq!(
        vault.env().auths(),
        vec![(
            alice.clone(),
            invocation(pool, "deposit", deposit, vec![debit])
        )]
    );
    events(&vault, &[(&asset, "transfer"), (pool, "deposit")]);
    vault.returns("total_assets", (), amount);
    token.returns("balance", (pool,), amount);
    token.returns("balance", (&alice,), 80_000_000i128);

    // Shares can change hands without an eligibility check. Redeem debits
    // shares and supply before calling the token. Both writes must unwind.
    policy.returns("is_eligible", (&bob,), false);
    vault.returns("transfer", (&alice, &bob, amount), ());
    events(&vault, &[(pool, "transfer")]);
    let redeem = (amount, &bob, &bob, &bob);
    denied(&vault, "redeem", redeem, 3);
    policy.returns("set_eligibility", (&bob, 2u32, 2_000u64), ());
    denied(&vault, "redeem", redeem, 4); // Valid grant, disallowed country.
    vault.returns("total_supply", (), amount);
    vault.returns("balance", (&bob,), amount);
    token.returns("balance", (pool,), amount);
    token.returns("balance", (&bob,), 0i128);

    policy.returns("set_eligibility", (&bob, 1u32, 2_000u64), ());
    vault.returns("redeem", redeem, amount);
    // The vault itself authorizes the outbound transfer as direct invoker.
    assert_eq!(
        vault.env().auths(),
        vec![(bob.clone(), invocation(pool, "redeem", redeem, vec![]))]
    );
    events(&vault, &[(&asset, "transfer"), (pool, "withdraw")]);
    vault.returns("total_supply", (), 0i128);
    vault.returns("total_assets", (), 0i128);
    vault.returns("balance", (&bob,), 0i128);
    token.returns("balance", (&bob,), amount);
    token.returns("total_supply", (), 100_000_000i128);
}
