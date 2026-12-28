//! Lifecycle probes in isolated hosts. This deliberately unrestricted
//! factory exists only for differential tests.
use super::{artifacts, Guest, Pair};
use soroban_sdk::{
    token,
    xdr::{Asset, Limits, WriteXdr},
    Bytes, BytesN, String,
};

fn publish(p: &Pair) -> BytesN<32> {
    let wasm = std::fs::read(artifacts().join("rust/reference_arithmetic.wasm")).unwrap();
    let bytes = Bytes::from_slice(p.env(), &wasm);
    let hash = p.env().crypto().sha256(&bytes).to_bytes();
    p.returns("publish", (bytes,), hash.clone());
    hash
}

fn lifetime(g: &Guest) -> u32 {
    let e = &g.env;
    e.as_contract(&g.address, || {
        e.executable_refs().get_ttl(&String::from_str(e, "stable"))
    })
}

#[test]
fn repeat_uploads_return_the_same_code_hash() {
    let p = Pair::new("factory");
    assert_eq!(publish(&p), publish(&p));
}

#[test]
fn invalid_wasm_cannot_be_uploaded() {
    let p = Pair::new("factory");
    p.rejects("publish", (Bytes::from_slice(p.env(), b"broken"),));
}

#[test]
fn deterministic_deployment_cannot_reuse_a_salt() {
    let p = Pair::new("factory");
    let hash = publish(&p);
    let salt = BytesN::from_array(p.env(), &[1; 32]);
    let target = p
        .env()
        .deployer()
        .with_address(p.rust.address.clone(), salt.clone())
        .deployed_address();
    p.returns("predict", (&salt,), (target.clone(), target.clone()));
    p.returns("create", (&salt, &hash), target.clone());
    assert!(target.exists());
    p.rejects("create", (&salt, &hash));
}

#[test]
fn missing_code_rejects_deployment_without_consuming_the_salt() {
    let p = Pair::new("factory");
    let salt = BytesN::from_array(p.env(), &[2; 32]);
    p.rejects("create", (&salt, BytesN::from_array(p.env(), &[7; 32])));
    let hash = publish(&p);
    p.compare("create", (&salt, &hash)).unwrap();
}

#[test]
fn native_asset_address_and_decimals_match_the_stellar_asset_contract() {
    let p = Pair::new("factory");
    let native = Bytes::from_slice(p.env(), &Asset::Native.to_xdr(Limits::none()).unwrap());
    let target = p
        .env()
        .deployer()
        .with_stellar_asset(native.clone())
        .deployed_address();
    p.returns("asset", (&native,), (target.clone(), target.clone()));
    assert_eq!(token::TokenClient::new(p.env(), &target).decimals(), 7);
}

#[test]
fn malformed_asset_data_is_rejected() {
    let p = Pair::new("factory");
    p.rejects("asset", (Bytes::from_slice(p.env(), &[255, 1]),));
}

#[test]
fn executable_reference_tag_and_expiration_track_the_published_hash() {
    let p = Pair::new("factory");
    let tag = String::from_str(p.env(), "stable");
    p.returns("info", (&tag,), (false, None::<BytesN<32>>, 100u32));
    let hash = publish(&p);
    p.returns("set", (&tag, &hash), ());
    assert_eq!(lifetime(&p.rust), 20000);
    assert_eq!(lifetime(&p.rattle), 20000);
    p.returns("renew", (&tag,), ());
    assert_eq!(lifetime(&p.rust), 35000);
    assert_eq!(lifetime(&p.rattle), 35000);
    p.returns("info", (&tag,), (true, Some(hash), 100u32));
}

#[test]
fn published_tag_resolves_to_a_new_subscription() {
    let p = Pair::new("factory");
    let tag = String::from_str(p.env(), "stable");
    let salt = BytesN::from_array(p.env(), &[2; 32]);
    let hash = publish(&p);
    p.returns("set", (&tag, &hash), ());
    let target = p
        .env()
        .deployer()
        .with_address(p.rust.address.clone(), salt.clone())
        .deployed_address();
    p.returns("subscribe", (&tag, salt), target.clone());
    assert!(target.exists());
}

#[test]
fn missing_reference_rejects_the_subscription() {
    let p = Pair::new("factory");
    p.rejects(
        "subscribe",
        (
            String::from_str(p.env(), "absent"),
            BytesN::from_array(p.env(), &[0; 32]),
        ),
    );
}

#[test]
fn replacing_the_contract_switches_its_interface_on_the_next_call() {
    let mut p = Pair::new("factory");
    let hash = publish(&p);
    p.returns("replace", (&hash,), ());
    p.reload_ledger();
    p.replacement_returns(&hash, "remainder", (-7i64, 3i64), -1i64);
}

#[test]
fn missing_code_hash_cannot_replace_a_running_contract() {
    let p = Pair::new("factory");
    p.rejects("replace", (BytesN::from_array(p.env(), &[0; 32]),));
    p.returns(
        "info",
        (String::from_str(p.env(), "ok"),),
        (false, None::<BytesN<32>>, 100u32),
    );
}

#[test]
fn constructor_builders_and_typed_vectors_initialize_the_same_admin() {
    use soroban_sdk::{
        symbol_short, testutils::Address as _, vec, Address, ContractExecutable,
        ContractExecutableRef,
    };
    let p = Pair::new("factory");
    let e = p.env();
    let admin = Address::generate(e);
    let wasm = std::fs::read(artifacts().join("rust/example_membership.wasm")).unwrap();
    let bytes = Bytes::from_slice(e, &wasm);
    let hash = e.crypto().sha256(&bytes).to_bytes();
    p.returns("publish", (bytes,), hash.clone());
    let tag = String::from_str(e, "stable");
    p.returns("set", (&tag, &hash), ());
    let mut deployed = std::vec::Vec::new();
    for i in 1..=4u8 {
        let salt = BytesN::from_array(e, &[i; 32]);
        let target = e
            .deployer()
            .with_address(p.rust.address.clone(), salt.clone())
            .deployed_address();
        match i {
            1 => p.returns("bootstrap", (&salt, &hash, &admin), target.clone()),
            2 => {
                p.rejects(
                    "create_many",
                    (&salt, &hash, vec![e, admin.clone(), admin.clone()]),
                );
                p.returns(
                    "create_many",
                    (&salt, &hash, vec![e, admin.clone()]),
                    target.clone(),
                )
            }
            _ => {
                let code = if i == 3 {
                    ContractExecutable::Wasm(hash.clone())
                } else {
                    ContractExecutable::ExternalRef(ContractExecutableRef {
                        owner: p.rust.address.clone(),
                        tag: tag.clone(),
                    })
                };
                p.returns("install", (&salt, code, &admin), target.clone())
            }
        }
        deployed.push(target);
    }
    // Pair checks both ledgers. Inspect after the last paired invocation,
    // as entering a contract also appends an authorization snapshot.
    for target in deployed {
        let stored: Option<Address> = e.as_contract(&target, || {
            e.storage().instance().get(&symbol_short!("Admin"))
        });
        assert_eq!(stored, Some(admin.clone()));
    }
}

#[test]
fn a_bound_executable_reference_resolves_after_the_owner_publishes() {
    let p = Pair::new("factory");
    let tag = String::from_str(p.env(), "stable");
    let salt = BytesN::from_array(p.env(), &[6; 32]);
    let hash = publish(&p);
    p.rejects("bind", (&salt, &tag));
    p.returns("set", (&tag, &hash), ());
    p.compare("bind", (&salt, &tag)).unwrap();
}

#[test]
fn dynamic_upgrades_follow_the_hash_or_tag() {
    use soroban_sdk::{ContractExecutable, ContractExecutableRef};
    for external in [false, true] {
        let mut p = Pair::new("factory");
        let tag = String::from_str(p.env(), "stable");
        let hash = publish(&p);
        let code = if external {
            p.returns("set", (&tag, &hash), ());
            ContractExecutable::ExternalRef(ContractExecutableRef {
                owner: p.rust.address.clone(),
                tag,
            })
        } else {
            ContractExecutable::Wasm(hash.clone())
        };
        p.returns("upgrade", (code,), ());
        p.reload_ledger();
        p.replacement_returns(&hash, "remainder", (-7i64, 3i64), -1i64);
    }
}
