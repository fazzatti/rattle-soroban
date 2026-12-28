//! The swap, both account callbacks and both asset contracts execute in
//! each host. Only the swap Wasm changes between the two executions.
use super::super::{artifacts, Guest, Pair};
use crate::{compare_state, metrics};
use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    testutils::EventSnapshot,
    token::{StellarAssetClient, TokenClient},
    xdr::{
        ContractEventBody, ContractEventType, Hash, HashIdPreimage,
        HashIdPreimageSorobanAuthorizationWithAddress, InvokeContractArgs, Limits, ScAddress,
        ScErrorCode, ScErrorType, ScVal, SorobanAddressCredentials,
        SorobanAuthorizationEntry as Approval, SorobanAuthorizedFunction,
        SorobanAuthorizedInvocation as Invocation, SorobanCredentials, WriteXdr,
    },
    Address, Bytes, BytesN, Env, TryFromVal,
};

fn call(target: &ScAddress, name: &str, args: Vec<ScVal>, children: Vec<Invocation>) -> Invocation {
    Invocation {
        function: SorobanAuthorizedFunction::ContractFn(InvokeContractArgs {
            contract_address: target.clone(),
            function_name: name.try_into().unwrap(),
            args: args.try_into().unwrap(),
        }),
        sub_invocations: children.try_into().unwrap(),
    }
}

fn sign(
    e: &Env,
    key: &SigningKey,
    address: &ScAddress,
    nonce: i64,
    invocation: Invocation,
) -> Approval {
    let request = HashIdPreimageSorobanAuthorizationWithAddress {
        network_id: Hash(e.ledger().network_id().to_array()),
        address: address.clone(),
        nonce,
        signature_expiration_ledger: 150,
        invocation,
    };
    let payload = HashIdPreimage::SorobanAuthorizationWithAddress(request.clone())
        .to_xdr(Limits::none())
        .unwrap();
    let digest = e.crypto().sha256(&Bytes::from_slice(e, &payload));
    let signature = key.sign(&digest.to_array()).to_bytes();
    Approval {
        root_invocation: request.invocation,
        credentials: SorobanCredentials::AddressV2(SorobanAddressCredentials {
            address: request.address,
            nonce,
            signature_expiration_ledger: request.signature_expiration_ledger,
            signature: BytesN::from_array(e, &signature).into(),
        }),
    }
}

fn addr(a: &ScAddress) -> ScVal {
    ScVal::Address(a.clone())
}

// Use the upstream simple_account Wasm and sign even the initial mint.
// A different signing key controls each trader's account.
fn setup(e: &Env, code: &[u8], keys: &[SigningKey; 2]) -> [ScAddress; 4] {
    let issue = |key: &SigningKey, amount: i128| {
        let public = BytesN::from_array(e, key.verifying_key().as_bytes());
        let owner = e.register(code, (public,));
        let token = e
            .register_stellar_asset_contract_v2(owner.clone())
            .address();
        let id = ScAddress::from(&owner);
        let asset = ScAddress::from(&token);
        let mint = call(&asset, "mint", vec![addr(&id), amount.into()], vec![]);
        e.set_auths(&[sign(e, key, &id, 1, mint)]);
        StellarAssetClient::new(e, &token).mint(&owner, &amount);
        (id, asset)
    };
    let (a, x) = issue(&keys[0], 1000);
    let (b, y) = issue(&keys[1], 5000);
    e.set_auths(&[]);
    [a, b, x, y]
}

fn balances(g: &Guest, ids: &[ScAddress; 4]) -> [i128; 6] {
    let [a, b, x, y] = ids
        .each_ref()
        .map(|id| Address::try_from_val(&g.env, id).unwrap());
    let x = TokenClient::new(&g.env, &x);
    let y = TokenClient::new(&g.env, &y);
    [
        x.balance(&a),
        x.balance(&b),
        x.balance(&g.address),
        y.balance(&a),
        y.balance(&b),
        y.balance(&g.address),
    ]
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Attempt {
    Missing,
    WrongChild,
    Settle,
    Replay,
}

fn transfers(events: &[EventSnapshot], ids: &[ScAddress; 4], swap: &ScAddress, step: Attempt) {
    let [a, b, x, y] = ids;
    let plan = [
        (x, a, swap, 1000i128),
        (x, swap, b, 950),
        (x, swap, a, 50),
        (y, b, swap, 5000),
        (y, swap, a, 4500),
        (y, swap, b, 500),
    ];
    // The second party's root matches in WrongChild. The first leg
    // executes completely before the second transfer fails authorization.
    let count = match step {
        Attempt::Missing | Attempt::Replay => 0,
        Attempt::WrongChild => 3,
        Attempt::Settle => 6,
    };
    assert_eq!(events.len(), count, "{step:?}");
    for (trace, (asset, from, to, amount)) in events.iter().zip(plan) {
        assert_eq!(trace.failed_call, step == Attempt::WrongChild);
        let event = &trace.event;
        assert_eq!(event.type_, ContractEventType::Contract);
        assert_eq!(
            event.contract_id.clone().map(ScAddress::Contract).as_ref(),
            Some(asset)
        );
        let ContractEventBody::V0(body) = &event.body;
        let [ScVal::Symbol(action), ScVal::Address(src), ScVal::Address(dst), ScVal::String(_)] =
            body.topics.as_slice()
        else {
            panic!("expected SAC transfer topics")
        };
        assert_eq!(action.0.as_slice(), b"transfer");
        assert_eq!((src, dst), (from, to));
        assert_eq!(body.data, ScVal::from(amount));
    }
}

#[test]
fn both_parties_must_sign_the_exact_nested_transfer_before_the_swap_can_commit() {
    let p = Pair::new("atomic_swap");
    let code = std::fs::read(artifacts().join("rust/reference_simple_account.wasm")).unwrap();
    let keys = [
        SigningKey::from_bytes(&[41; 32]),
        SigningKey::from_bytes(&[43; 32]),
    ];
    let ids = setup(p.env(), &code, &keys);
    assert_eq!(ids, setup(&p.rattle.env, &code, &keys));
    compare_state(p.rattle.state(), p.rust.state());
    let [a, b, x, y] = &ids;
    let swap = ScAddress::from(&p.rust.address);
    let args = [
        addr(a),
        addr(b),
        addr(x),
        addr(y),
        1000i128.into(),
        4500i128.into(),
        5000i128.into(),
        950i128.into(),
    ];
    // Each party signs just its own offer, in its own token order, and
    // the one transfer that debits it. Refunds are the swap's own calls.
    let offer = |who, sell, buy, spend: i128, minimum: i128, debit: i128| {
        let transfer = call(
            sell,
            "transfer",
            vec![addr(who), addr(&swap), debit.into()],
            vec![],
        );
        call(
            &swap,
            "swap",
            vec![addr(sell), addr(buy), spend.into(), minimum.into()],
            vec![transfer],
        )
    };
    let first = sign(p.env(), &keys[0], a, 101, offer(a, x, y, 1000, 4500, 1000));
    let second = |debit| sign(p.env(), &keys[1], b, 102, offer(b, y, x, 5000, 950, debit));
    // Re-sign the mismatched child so signature verification passes.
    // Reuse the same nonces for a valid retry after both failures.
    let wrong = [first.clone(), second(4999)];
    let valid = [first, second(5000)];
    for (step, entries) in [
        (Attempt::Missing, &valid[..1]),
        (Attempt::WrongChild, &wrong[..]),
        (Attempt::Settle, &valid[..]),
        (Attempt::Replay, &valid[..]),
    ] {
        let commit = step == Attempt::Settle;
        if commit {
            p.check_arguments("swap", &args);
        }
        let invoke = |g: &Guest| {
            let before = g.state();
            g.env.set_auths(entries);
            let tx = g.simulate_with_auths(&g.address, "swap", &args, Some(entries));
            let result = g.call("swap", &args);
            // SDK try_call deliberately maps recoverable host errors to
            // Context/InvalidAction. Simulation retains the underlying code.
            if commit {
                assert_eq!(result, Ok(ScVal::Void));
                assert_eq!(tx.result, result);
            } else {
                let code = if step == Attempt::Replay {
                    ScErrorCode::ExistingValue
                } else {
                    ScErrorCode::InvalidAction
                };
                assert_eq!(tx.result, Err((ScErrorType::Auth, code).into()), "{step:?}");
                assert_eq!(
                    result,
                    Err((ScErrorType::Context, ScErrorCode::InvalidAction).into()),
                    "{step:?}"
                );
            }
            let after = g.state();
            // Invocation metering clears the host event buffer at the
            // start of each top-level call. This is the entire swap trace.
            let events = &after.events.0;
            transfers(events, &ids, &swap, step);
            if commit {
                let expected = vec![
                    (a.clone(), valid[0].root_invocation.clone()),
                    (b.clone(), valid[1].root_invocation.clone()),
                ];
                assert_eq!(after.auth.0.last(), Some(&expected));
                let published: Vec<_> = events.iter().map(|trace| trace.event.clone()).collect();
                tx.check_effects(&published);
            } else {
                assert_eq!(after.ledger, before.ledger, "{step:?} changed the ledger");
                tx.check_effects(&[]);
            }
            (tx, result, after)
        };
        let (reference, expected, original) = invoke(&p.rust);
        let (actual, result, migrated) = invoke(&p.rattle);
        assert_eq!(result, expected);
        compare_state(migrated, original);
        metrics::record(&p, "swap", commit, actual, reference);
        let expected = match step {
            Attempt::Missing | Attempt::WrongChild => [1000, 0, 0, 0, 5000, 0],
            Attempt::Settle | Attempt::Replay => [50, 950, 0, 4500, 500, 0],
        };
        for g in [&p.rust, &p.rattle] {
            assert_eq!(balances(g, &ids), expected, "{step:?}");
        }
    }
}
