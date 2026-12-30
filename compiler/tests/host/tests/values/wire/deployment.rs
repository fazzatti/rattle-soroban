//! Compare deployment addresses with the pinned native SDK even without
//! the optional rustc Wasm build. Only Wasm guests have relative handles.
#[allow(deprecated, unused_attributes)]
mod native {
    include!(concat!(
        env!("OUT_DIR"),
        "/values/wire/deployment_inputs.rs"
    ));
}

use native::FactoryClient;
use rattle_soroban::compile_unverified;
use soroban_sdk::{
    symbol_short, testutils::EnvTestConfig, Address, Bytes, BytesN, Env, Error, Val, Vec,
};

fn env() -> Env {
    Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    })
}

fn address(e: &Env, factory: &Address, salt: &BytesN<32>) -> Address {
    e.deployer()
        .with_address(factory.clone(), salt.clone())
        .deployed_address()
}

fn stored(e: &Env, id: &Address, key: u32) -> Option<u32> {
    e.as_contract(id, || e.storage().instance().get(&key))
}

fn predictions(e: &Env, id: &Address, compiler: &str) {
    let c = FactoryClient::new(e, id);
    let msg = Bytes::from_slice(e, b"deployment-inputs");
    let second = e.crypto().keccak256(&msg).to_bytes();
    assert_eq!(
        c.hashes(&msg),
        (
            e.crypto().sha256(&msg).to_bytes(),
            second.clone(),
            32,
            address(e, id, &second)
        ),
        "{compiler} hash views"
    );
    let salt = BytesN::from_array(e, &[17; 32]);
    let expected = address(e, id, &salt);
    assert_eq!(
        c.ids(&salt),
        (expected.clone(), expected.clone(), 13453),
        "{compiler} salt order"
    );
    let asset = Bytes::from_slice(e, &[0; 4]);
    let native = e
        .deployer()
        .with_stellar_asset(asset.clone())
        .deployed_address();
    assert_eq!(
        c.assets(&asset),
        (native.clone(), native.clone(), native),
        "{compiler} byte inputs"
    );
    assert_eq!(
        stored(e, id, 1),
        Some(134536),
        "{compiler} blanket conversion count"
    );
    assert_eq!(c.raw(&salt.to_val()), expected, "{compiler} checked Val");
}

#[test]
fn deployment_inputs_observe_the_same_addresses_and_order_as_the_sdk() {
    let e = env();
    let id = e.register(native::Factory, ());
    predictions(&e, &id, "native SDK");
    for (compiler, bytes) in super::emitted_guests(include_str!("deployment_inputs.rt")) {
        let e = env();
        let id = e.register(bytes.as_slice(), ());
        predictions(&e, &id, compiler);
        let salt = BytesN::from_array(&e, &[33; 32]);
        assert_eq!(
            FactoryClient::new(&e, &id).gap(&salt),
            4,
            "{compiler} current address between evaluation and conversion"
        );
        let id = e.register(bytes.as_slice(), ());
        let c = FactoryClient::new(&e, &id);
        let wrong = Val::from_u32(3).to_val();
        for raw in [
            wrong,
            Bytes::from_slice(&e, &[1; 31]).to_val(),
            Bytes::from_slice(&e, &[1; 33]).to_val(),
        ] {
            assert!(c.try_raw(&raw).is_err(), "{compiler} invalid salt");
            e.as_contract(&id, || assert!(!e.storage().instance().has(&3u32)));
        }
        for (early, code) in [(true, 7), (false, 9)] {
            assert_eq!(
                c.try_reject(&salt, &wrong, &early),
                Err(Ok(Error::from_contract_error(code))),
                "{compiler} argument traps before conversion"
            );
            e.as_contract(&id, || assert!(!e.storage().instance().has(&3u32)));
        }
        assert!(c
            .try_publish(&Bytes::from_slice(&e, b"not a module"))
            .is_err());
        assert_eq!(
            stored(&e, &id, 1),
            None,
            "{compiler} upload converter rolled back"
        );
    }
}

#[test]
fn uploads_both_deployments_and_replacement_use_the_exact_hash() {
    let child = compile_unverified(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,Env};
        #[contract] pub struct Child;
        #[contractimpl] impl Child{
            pub fn __constructor(e:Env,n:u32){e.storage().instance().set(&1u32,&n);}
            pub fn read(e:Env)->u32{e.storage().instance().get(&1u32).unwrap()}
        }"#,
    )
    .unwrap()
    .wasm;
    let plain = compile_unverified(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,Env};
        #[contract] pub struct Plain;
        #[contractimpl] impl Plain{
            pub fn read(e:Env)->u32{e.storage().instance().get(&1u32).unwrap_or(0)}
        }"#,
    )
    .unwrap()
    .wasm;
    for (compiler, bytes) in super::emitted_guests(include_str!("deployment_inputs.rt")) {
        let e = env();
        let id = e.register(bytes.as_slice(), ());
        let c = FactoryClient::new(&e, &id);
        let hash = c.publish(&Bytes::from_slice(&e, &child));
        assert_eq!(
            hash,
            e.deployer().upload_contract_wasm(child.as_slice()),
            "{compiler} upload hash"
        );
        assert_eq!(
            stored(&e, &id, 1),
            Some(6),
            "{compiler} one upload conversion"
        );
        let read =
            |who: &Address| e.invoke_contract::<u32>(who, &symbol_short!("read"), Vec::new(&e));
        for (marker, byte, n, order) in [(false, 21, 73, 123), (true, 22, 91, 1234)] {
            let salt = BytesN::from_array(&e, &[byte; 32]);
            let (who, seen) = c.install(&salt, &hash, &n, &marker);
            assert_eq!(who, address(&e, &id, &salt), "{compiler} create");
            assert_eq!(seen, order, "{compiler} operands then encoders");
            assert_eq!(stored(&e, &id, 1), Some(order));
            assert_eq!(read(&who), n, "{compiler} constructor");
        }
        let code = e.deployer().upload_contract_wasm(plain.as_slice());
        let salt = BytesN::from_array(&e, &[23; 32]);
        let child = c.legacy(&salt, &code);
        assert_eq!(child, address(&e, &id, &salt), "{compiler} legacy deploy");
        assert_eq!(read(&child), 0);
        assert_eq!(
            stored(&e, &id, 1),
            Some(12343),
            "{compiler} one legacy conversion"
        );
        for (marked, byte, n, order) in [(false, 24, 17, 12), (true, 25, 19, 124)] {
            let salt = BytesN::from_array(&e, &[byte; 32]);
            let (who, observed) = c.external(&salt, &hash, &n, &marked);
            assert_eq!(who, address(&e, &id, &salt), "{compiler} external address");
            assert_eq!(
                observed, order,
                "{compiler} descriptor then fields then encoder"
            );
            assert_eq!(read(&who), n, "{compiler} external constructor");
        }
        c.replace(&code);
        assert_eq!(
            read(&id),
            3,
            "{compiler} replacement reads the converted guest's state"
        );
    }
}
