//! Exercise the SDK's full ConstructorArgs tuple using real deployments.
#[allow(unused_attributes, clippy::too_many_arguments)]
mod native {
    include!(concat!(
        env!("OUT_DIR"),
        "/values/wire/constructor_thirteen.rs"
    ));
}

use native::QuarterClient;
use soroban_sdk::{testutils::EnvTestConfig, Address, BytesN, ConstructorArgs, Env, Vec};

fn initial() -> impl ConstructorArgs {
    (
        1u32, 2u32, 3u32, 4u32, 5u32, 6u32, 7u32, 8u32, 9u32, 10u32, 11u32, 12u32, 13u32,
    )
}

fn exercise(e: &Env, factory: &Address, code: &BytesN<32>, compiler: &str) {
    let parent = QuarterClient::new(e, factory);
    let original = Vec::from_array(e, [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
    assert_eq!(parent.weeks(), original, "{compiler} host registration");
    for (reverse, byte) in [(false, 41u8), (true, 43u8)] {
        let salt = BytesN::from_array(e, &[byte; 32]);
        let expected = e
            .deployer()
            .with_address(factory.clone(), salt.clone())
            .deployed_address();
        let child = parent.install(code, &salt, &0, &u32::MAX, &reverse);
        assert_eq!(child, expected, "{compiler} child address");
        let mut fields = [0u32, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, u32::MAX];
        if reverse {
            fields.reverse();
        }
        let values = Vec::from_array(e, fields);
        let installed = QuarterClient::new(e, &child);
        assert_eq!(installed.weeks(), values, "{compiler} constructor fields");
        assert!(parent.try_install(code, &salt, &1, &2, &reverse).is_err());
        assert_eq!(installed.weeks(), values, "{compiler} duplicate salt");
        assert_eq!(parent.weeks(), original, "{compiler} parent unchanged");
    }
}

#[test]
fn literal_and_bound_thirteen_field_tuples_deploy_the_expected_schedule() {
    for (compiler, wasm) in super::emitted_guests(include_str!("constructor_thirteen.rt")) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let code = e.deployer().upload_contract_wasm(wasm.as_slice());
        // Cross-check the child with a native SDK caller in ordinary Cargo
        // tests too. Each Wasm factory then deploys its own compiler's child.
        let native = e.register(native::Quarter, initial());
        exercise(&e, &native, &code, "native SDK");
        let factory = e.register(wasm.as_slice(), initial());
        exercise(&e, &factory, &code, compiler);
    }
}
