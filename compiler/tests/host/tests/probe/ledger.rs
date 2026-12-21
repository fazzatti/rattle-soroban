use crate::Guest;
use rattle_soroban::compile_unverified;
use soroban_sdk::{
    testutils::{storage::Persistent as _, Address as _, Ledger},
    token, vec,
    xdr::{Asset, Limits, WriteXdr},
    Address, Bytes, BytesN, Env, IntoVal, String, Symbol, Val, Vec,
};

fn hello(e: &Env) -> Bytes {
    let wasm = compile_unverified(include_str!("../../../../../examples/hello-world/hello.rt"))
        .unwrap()
        .wasm;
    Bytes::from_slice(e, &wasm)
}

#[test]
fn storage_durability_and_both_ttl_rules_match_the_sdk() {
    let g = Guest::new();
    let e = &g.env;
    e.ledger().set_max_entry_ttl(100_000);
    let key = Symbol::new(e, "credit");
    g.call::<()>("put_contract_data", (&key, 33i128, 1u32));
    assert!(g.call::<bool>("has_contract_data", (&key, 1u32)));
    assert!(!g.call::<bool>("has_contract_data", (&key, 0u32)));
    assert_eq!(g.call::<i128>("get_contract_data", (&key, 1u32)), 33);
    g.call::<()>(
        "extend_contract_data_ttl",
        (&key, 1u32, 30_000u32, 40_000u32),
    );
    assert_eq!(
        e.as_contract(&g.id, || e.storage().persistent().get_ttl(&key)),
        40_000
    );
    g.call::<()>(
        "extend_contract_data_ttl_v2",
        (&key, 1u32, 60_000u32, 1u32, 5_000u32),
    );
    assert_eq!(
        e.as_contract(&g.id, || e.storage().persistent().get_ttl(&key)),
        45_000
    );
    g.call::<()>("del_contract_data", (&key, 1u32));
    assert!(!g.call::<bool>("has_contract_data", (&key, 1u32)));
}

#[test]
fn code_and_instance_rent_can_be_extended_independently() {
    let g = Guest::new();
    let e = &g.env;
    e.ledger().set_max_entry_ttl(100_000);
    g.call::<()>(
        "extend_current_contract_instance_and_code_ttl",
        (30_000u32, 35_000u32),
    );
    g.call::<()>(
        "extend_contract_instance_and_code_ttl",
        (&g.id, 40_000u32, 45_000u32),
    );
    g.call::<()>(
        "extend_contract_instance_ttl",
        (&g.id, 46_000u32, 47_000u32),
    );
    g.call::<()>("extend_contract_code_ttl", (&g.id, 46_000u32, 48_000u32));
    g.call::<()>(
        "extend_contract_instance_and_code_ttl_v2",
        (&g.id, 1u32, 55_000u32, 1u32, 2_000u32),
    );
    use soroban_sdk::testutils::Deployer as _;
    assert_eq!(e.deployer().get_contract_instance_ttl(&g.id), 49_000);
    assert_eq!(e.deployer().get_contract_code_ttl(&g.id), 48_000);
}

#[test]
fn a_guest_can_create_the_native_stellar_asset_contract_at_its_predicted_id() {
    let g = Guest::new();
    let e = &g.env;
    let xdr = Bytes::from_slice(e, &Asset::Native.to_xdr(Limits::none()).unwrap());
    let expected = g.call::<Address>("get_asset_contract_id", (&xdr,));
    let asset = g.call::<Address>("create_asset_contract", (xdr,));
    assert_eq!(asset, expected);
    assert_eq!(token::Client::new(e, &asset).decimals(), 7);
}

#[test]
fn upload_deploy_and_both_kinds_of_call_use_the_predicted_contract_id() {
    let g = Guest::new();
    let e = &g.env;
    e.mock_all_auths();
    let hash = g.call::<BytesN<32>>("upload_wasm", (hello(e),));
    let salt = BytesN::from_array(e, &[2; 32]);
    let expected = g.call::<Address>("get_contract_id", (&g.id, &salt));
    let id = g.call::<Address>("create_contract", (&g.id, hash, salt));
    assert_eq!(id, expected);
    let selector = Symbol::new(e, "hello");
    let args = Vec::<Val>::new(e);
    let result = g.call::<String>("call", (&id, &selector, &args));
    assert_eq!(result, String::from_str(e, "Hello, World!"));
    assert_eq!(
        g.call::<String>("try_call", (&id, &selector, &args)),
        result
    );
}

#[test]
fn a_child_receives_the_parent_supplied_constructor_arguments() {
    let g = Guest::new();
    let e = &g.env;
    e.mock_all_auths();
    let module = compile_unverified(include_str!(
        "../../../../../examples/membership/membership.rt"
    ))
    .unwrap();
    let hash = e.deployer().upload_contract_wasm(module.wasm.as_slice());
    let salt = BytesN::from_array(e, &[3; 32]);
    let admin = Address::generate(e);
    let args: Vec<Val> = vec![e, admin.clone().into_val(e)];
    let id = g.call::<Address>(
        "create_contract_with_constructor",
        (&g.id, hash, salt, args),
    );
    let subscriber = Address::generate(e);
    e.invoke_contract::<()>(
        &id,
        &Symbol::new(e, "grant"),
        (&subscriber, 100u32).into_val(e),
    );
    assert_eq!(e.auths()[0].0, admin);
    assert!(e.invoke_contract::<bool>(&id, &Symbol::new(e, "active"), (subscriber,).into_val(e)));
}

#[test]
fn the_next_call_after_a_wasm_upgrade_runs_the_new_code() {
    let g = Guest::new();
    let e = &g.env;
    let hash = e.deployer().upload_contract_wasm(hello(e));
    g.call::<()>("update_current_contract_wasm", (hash,));
    assert_eq!(
        e.invoke_contract::<String>(&g.id, &Symbol::new(e, "hello"), vec![e]),
        String::from_str(e, "Hello, World!")
    );
}

#[test]
fn a_contract_can_deploy_and_adopt_a_shared_executable() {
    let g = Guest::new();
    let e = &g.env;
    e.mock_all_auths();
    let owner = e.register(crate::WASM.as_slice(), ());
    let hash = e.deployer().upload_contract_wasm(hello(e));
    let release = String::from_str(e, "stable");
    e.as_contract(&owner, || e.executable_refs().set(&release, &hash));
    let tag = g.call::<Val>("create_executable_tag", (release,));
    let salt = BytesN::from_array(e, &[9; 32]);
    let child = g.call::<Address>(
        "create_external_ref_contract",
        (&g.id, &owner, tag, salt, Vec::<Val>::new(e)),
    );
    let method = Symbol::new(e, "hello");
    assert_eq!(
        e.invoke_contract::<String>(&child, &method, vec![e]),
        String::from_str(e, "Hello, World!")
    );
    g.call::<()>("update_current_contract_executable_ref", (&owner, tag));
    assert_eq!(
        e.invoke_contract::<String>(&g.id, &method, vec![e]),
        String::from_str(e, "Hello, World!")
    );
}
