use super::support::*;
use soroban_sdk::{
    contractclient,
    testutils::{Address as _, MockAuth, MockAuthInvoke},
    token, Address, Env, IntoVal,
};

#[contractclient(name = "TreasuryClient")]
pub trait Treasury {
    fn pay(e: Env, to: Address, amount: i128);
    fn settle(e: Env, asset: Address, from: Address, to: Address, amount: i128);
}

const SOURCE: &str = include_str!("../../../fixtures/delegation.rt");

struct Setup {
    e: Env,
    controller: Address,
    vault: Address,
    router: Address,
    token: Address,
    payee: Address,
}

fn setup(source: &str) -> Setup {
    let e = environment();
    let controller = Address::generate(&e);
    let backing = e.register_stellar_asset_contract_v2(Address::generate(&e));
    let token = backing.address();
    let router = e.register(
        checked(source).as_slice(),
        (&controller, Address::generate(&e), &token),
    );
    let vault = e.register(checked(SOURCE).as_slice(), (&controller, &router, &token));
    token::StellarAssetClient::new(&e, &token)
        .mock_all_auths()
        .mint(&vault, &100);
    let payee = Address::generate(&e);
    Setup {
        e,
        controller,
        vault,
        router,
        token,
        payee,
    }
}

#[test]
fn an_exact_nested_authorization_allows_a_payment_without_a_treasury_signature() {
    let Setup {
        e,
        controller,
        vault,
        token,
        payee,
        ..
    } = setup(SOURCE);
    let funds = token::Client::new(&e, &token);
    let c = TreasuryClient::new(&e, &vault);
    c.mock_auths(&[MockAuth {
        address: &controller,
        invoke: &MockAuthInvoke {
            contract: &vault,
            fn_name: "pay",
            args: (&payee, 40i128).into_val(&e),
            sub_invokes: &[],
        },
    }])
    .pay(&payee, &40);
    assert_eq!(funds.balance(&vault), 60);
    assert_eq!(funds.balance(&payee), 40);
}

#[test]
fn a_router_cannot_substitute_a_different_amount() {
    let altered = SOURCE.replace(
        "token::transfer(asset, from, to, amount)",
        "token::transfer(asset, from, to, amount+1)",
    );
    let Setup {
        e,
        controller,
        vault,
        token,
        payee,
        ..
    } = setup(&altered);
    let funds = token::Client::new(&e, &token);
    let c = TreasuryClient::new(&e, &vault);
    let result = c
        .mock_auths(&[MockAuth {
            address: &controller,
            invoke: &MockAuthInvoke {
                contract: &vault,
                fn_name: "pay",
                args: (&payee, 40i128).into_val(&e),
                sub_invokes: &[],
            },
        }])
        .try_pay(&payee, &40);
    assert!(result.is_err());
    assert_eq!(funds.balance(&vault), 100);
    assert_eq!(funds.balance(&payee), 0);
}

#[test]
fn direct_calls_to_the_router_have_no_spending_power() {
    let Setup {
        e,
        vault,
        router,
        token,
        payee,
        ..
    } = setup(SOURCE);
    let c = TreasuryClient::new(&e, &router);
    assert!(c.try_settle(&token, &vault, &payee, &40).is_err());
    assert_eq!(token::Client::new(&e, &token).balance(&vault), 100);
}
