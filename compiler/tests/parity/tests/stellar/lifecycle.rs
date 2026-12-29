//! Cross-contract imports, constructors, pause control and upgrades. Both
//! isolated hosts install the same independently compiled callee so its
//! ledger entries and events can be compared literally.
use super::{artifacts, deploy, record_auth, Guest, Pair};
use soroban_sdk::{
    testutils::Address as _,
    xdr::{ScAddress, ScVal},
    Address, Bytes, BytesN, Error, IntoVal, TryFromVal, Val, Vec,
};

fn source(name: &str) -> std::vec::Vec<u8> {
    std::fs::read(artifacts().join(format!("rust/reference_{name}.wasm"))).unwrap()
}

fn install(p: &Pair, name: &str) -> Address {
    let wasm = source(name);
    let a = p.env().register(wasm.as_slice(), ());
    let b = p.rattle.env.register(wasm.as_slice(), ());
    assert_eq!(ScAddress::from(&a), ScAddress::from(&b));
    a
}

#[test]
fn checked_addition_crosses_an_imported_contract_boundary() {
    let sums = Pair::new("cross_contract_contract_a");
    let caller = Pair::new("cross_contract_contract_b");
    let id = install(&caller, "cross_contract_contract_a");
    for (x, y) in [(0u32, 0u32), (19, 23), (u32::MAX, 0), (1, u32::MAX)] {
        if let Some(z) = x.checked_add(y) {
            sums.returns("add", (x, y), z);
            caller.returns("add_with", (&id, x, y), z);
        } else {
            sums.rejects("add", (x, y));
            caller.rejects("add_with", (&id, x, y));
        }
    }
}

#[test]
fn two_counters_recover_after_the_pause_is_lifted() {
    let plain = Pair::new("increment_with_fuzz");
    let control = Pair::new("pause");
    control.returns("paused", (), false);
    for value in [true, false] {
        control.returns("set", (value,), ());
        control.returns("paused", (), value);
    }
    let gate = source("pause");
    let (guarded, pause) = deploy("increment_with_pause", |g, wasm| {
        let pause = g.env.register(gate.as_slice(), ());
        g.register(&g.address.clone(), wasm, (&pause,));
        ScAddress::from(&pause)
    });
    for n in 1..=3u32 {
        plain.returns("increment", (), n);
        for paused in [true, false] {
            for g in [&guarded.rust, &guarded.rattle] {
                let id = Address::try_from_val(&g.env, &pause).unwrap();
                assert_eq!(
                    g.call_at(&id, "set", &[ScVal::Bool(paused)]),
                    Ok(ScVal::Void)
                );
            }
            if paused {
                assert_eq!(
                    guarded.compare("increment", ()),
                    Err(Error::from_contract_error(1))
                );
            } else {
                guarded.returns("increment", (), n);
            }
        }
    }
}

fn with_admin(name: &'static str) -> Pair {
    let (p, ()) = deploy(name, |g, wasm| {
        let admin = Address::generate(&g.env);
        g.register(&g.address.clone(), wasm, (admin,));
    });
    p
}

fn upload(g: &Guest, name: &str) -> BytesN<32> {
    g.env
        .deployer()
        .upload_contract_wasm(Bytes::from_slice(&g.env, &source(name)))
}

fn shared_upload(p: &Pair, name: &str) -> BytesN<32> {
    let hash = upload(&p.rust, name);
    assert_eq!(hash.to_array(), upload(&p.rattle, name).to_array());
    hash
}

#[test]
fn deployment_runs_the_constructor_and_protects_the_salt() {
    let (child, ()) = deploy("deployer_contract", |g, wasm| {
        g.register(&g.address.clone(), wasm, (42u32,))
    });
    child.returns("value", (), 42u32);
    let p = with_admin("deployer_deployer");
    let e = p.env();
    let hash = shared_upload(&p, "deployer_contract");
    let salt = BytesN::from_array(e, &[9; 32]);
    let constructor: Vec<Val> = (42u32,).into_val(e);
    let args = (&hash, &salt, &constructor);
    p.rejects("deploy", args);
    record_auth(&p);
    let dest = e
        .deployer()
        .with_address(p.rust.address.clone(), salt.clone())
        .deployed_address();
    p.returns("deploy", args, dest.clone());
    p.rejects("deploy", args);
    for g in [&p.rust, &p.rattle] {
        let id = Address::try_from_val(&g.env, &ScAddress::from(&dest)).unwrap();
        assert_eq!(g.call_at(&id, "value", &[]), Ok(ScVal::U32(42)));
    }
}

#[test]
fn upgraded_and_fresh_instances_use_their_respective_admin_keys() {
    let mut old = with_admin("upgradeable_contract_old_contract");
    old.returns("version", (), 1u32);
    let next = shared_upload(&old, "upgradeable_contract_new_contract");
    old.rejects("upgrade", (&next,));
    record_auth(&old);
    old.rejects("upgrade", (BytesN::from_array(old.env(), &[7; 32]),));
    old.returns("version", (), 1u32);
    old.returns("upgrade", (&next,), ());
    old.reload_ledger();
    record_auth(&old);
    old.replacement_returns(&next, "version", (), 2u32);
    old.replacement_returns(&next, "handle_upgrade", (), ());
    old.replacement_returns(&next, "new_v2_fn", (), 1_010_101u32);

    let mut fresh = with_admin("upgradeable_contract_new_contract");
    fresh.returns("version", (), 2u32);
    fresh.returns("new_v2_fn", (), 1_010_101u32);
    fresh.rejects("handle_upgrade", ());
    record_auth(&fresh);
    fresh.returns("handle_upgrade", (), ());
    fresh.returns("handle_upgrade", (), ());
    let previous = shared_upload(&fresh, "upgradeable_contract_old_contract");
    fresh.returns("upgrade", (&previous,), ());
    fresh.reload_ledger();
    record_auth(&fresh);
    fresh.replacement_returns(&previous, "version", (), 1u32);
}

#[test]
fn the_workspace_trait_and_its_client_use_the_same_signature() {
    let sums = Pair::new("workspace_contract_a");
    let caller = Pair::new("workspace_contract_b");
    let address = install(&caller, "workspace_contract_a");
    for (x, y) in [(0u32, 0u32), (19, 23), (u32::MAX, 0), (u32::MAX, 1)] {
        if let Some(total) = x.checked_add(y) {
            sums.returns("add", (x, y), total);
            caller.returns("add_with", (&address, x, y), total);
        } else {
            sums.rejects("add", (x, y));
            caller.rejects("add_with", (&address, x, y));
        }
    }
}

#[test]
fn the_outer_contract_authorizes_a_cross_contract_call_two_levels_deep() {
    // The three participants are instances at different addresses
    // of the same guest in each world. Compare the whole nested call.
    let (p, (b, c)) = deploy("deep_contract_auth", |g, wasm| {
        g.register(&g.address.clone(), wasm, ());
        let b = Address::generate(&g.env);
        let c = Address::generate(&g.env);
        g.register(&b, wasm, ());
        g.register(&c, wasm, ());
        (ScAddress::from(&b), ScAddress::from(&c))
    });
    let b = Address::try_from_val(p.env(), &b).unwrap();
    let c = Address::try_from_val(p.env(), &c).unwrap();
    p.returns("call_b", (&b, &c), ());
    let signer = Address::generate(p.env());
    p.rejects("authorized_fn_b", (&signer, &c));
    p.rejects("authorized_fn_c", (&signer,));
    record_auth(&p);
    p.returns("authorized_fn_b", (&signer, &c), ());
    p.returns("authorized_fn_c", (&signer,), ());
}
