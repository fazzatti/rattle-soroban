//! Compare the SDK-defined interface as an implementation, including
//! forwarding into an independently registered Stellar Asset Contract.
use super::Pair;
use soroban_sdk::{
    testutils::{Address as _, IssuerFlags},
    token::TokenClient,
    Address, Env,
};

fn setup() -> (Pair, [Address; 5]) {
    fn accounts(e: &Env) -> [Address; 5] {
        let admin = Address::generate(e);
        let from = Address::generate(e);
        let to = Address::generate(e);
        let operator = Address::generate(e);
        let sac = e.register_stellar_asset_contract_v2(admin.clone());
        sac.issuer().set_flag(IssuerFlags::RevocableFlag);
        sac.issuer().set_flag(IssuerFlags::ClawbackEnabledFlag);
        e.mock_all_auths_allowing_non_root_auth();
        [sac.address(), admin, from, to, operator]
    }
    let p = Pair::new("asset");
    let user = accounts(p.env());
    assert_eq!(user, accounts(&p.rattle.env));
    p.returns("bind", (&user[0],), ());
    p.rejects("bind", (&user[2],));
    (p, user)
}

#[test]
fn forwarding_preserves_metadata_and_admin_rotation() {
    let (p, [a, admin, _, to, ..]) = setup();
    let t = TokenClient::new(p.env(), &a);
    let name = t.name();
    let symbol = t.symbol();
    // Keep both hosts' invocation and authorization histories aligned.
    let other = TokenClient::new(&p.rattle.env, &a);
    assert_eq!(name, other.name());
    assert_eq!(symbol, other.symbol());
    p.returns("name", (), name);
    p.returns("symbol", (), symbol);
    p.returns("decimals", (), 7u32);
    p.returns("admin", (), admin);
    p.returns("set_admin", (&to,), ());
    p.returns("admin", (), to);
}

#[test]
fn the_stellar_asset_interface_forwards_successes_and_failures() {
    let (p, [_, _, from, to, op]) = setup();
    p.returns("trust", (&to,), ());
    p.returns("mint", (&from, 150i128), ());
    p.returns("balance", (&from,), 150i128);
    p.returns("transfer", (&from, &to, 1i128), ());
    p.returns("approve", (&from, &op, 15i128, 160u32), ());
    p.returns("transfer_from", (&op, &from, &to, 5i128), ());
    p.returns("allowance", (&from, &op), 10i128);
    p.rejects("burn_from", (&op, &from, 11i128));
    p.returns("burn_from", (&op, &from, 7i128), ());
    p.returns("burn", (&from, 2i128), ());
    p.returns("balance", (&from,), 135i128);
    p.returns("clawback", (&from, 25i128), ());
    p.returns("balance", (&from,), 110i128);
    p.returns("authorized", (&from,), true);
    p.returns("set_authorized", (&from, false), ());
    p.returns("authorized", (&from,), false);
    p.rejects("transfer", (&from, &to, 1i128));
    p.returns("balance", (&to,), 6i128);
    p.returns("allowance", (&from, &op), 3i128);
}
