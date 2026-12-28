use rattle_soroban::{compile, verifier::verify};
use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Ledger},
    token, Address, Env, String,
};
use std::sync::LazyLock;

pub fn environment() -> Env {
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    env.ledger().set_sequence_number(100);
    env.ledger().set_timestamp(1_000);
    env
}

pub fn checked(source: &str) -> Vec<u8> {
    let compiled = compile(source, true).unwrap();
    verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None).unwrap();
    compiled.wasm
}

pub fn asset(env: &Env, payer: &Address) -> Address {
    let admin = Address::generate(env);
    let id = env.register_stellar_asset_contract_v2(admin).address();
    token::StellarAssetClient::new(env, &id).mint(payer, &100_000);
    id
}

pub fn vault(env: &Env, asset: &Address) -> Address {
    scaled_vault(env, asset, 0)
}

pub fn scaled_vault(env: &Env, asset: &Address, offset: u32) -> Address {
    env.register(
        VAULT.as_slice(),
        (
            String::from_str(env, "Testnet Vault Share"),
            String::from_str(env, "TVS"),
            asset,
            offset,
        ),
    )
}

pub fn policy(env: &Env, admin: &Address, issuer: &Address) -> Address {
    env.register(POLICY.as_slice(), (admin, issuer))
}

pub fn rwa(env: &Env, admin: &Address, manager: &Address, policy: &Address) -> Address {
    with_policies(env, admin, manager, policy, policy)
}

pub fn with_policies(
    env: &Env,
    admin: &Address,
    manager: &Address,
    compliance: &Address,
    identity: &Address,
) -> Address {
    env.register(
        RWA.as_slice(),
        (
            String::from_str(env, "Testnet Participation Unit"),
            String::from_str(env, "TPU"),
            admin,
            manager,
            compliance,
            identity,
        ),
    )
}

pub fn invoice(env: &Env, merchant: &Address, asset: &Address) -> Address {
    env.register(INVOICE.as_slice(), (merchant, asset))
}

pub fn membership(env: &Env, admin: &Address) -> Address {
    env.register(MEMBERSHIP.as_slice(), (admin,))
}

pub static COUNTER: LazyLock<Vec<u8>> = LazyLock::new(|| {
    checked(include_str!(
        "../../../../../examples/verified-counter/counter.rt"
    ))
});
pub static HELLO: LazyLock<Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../../../examples/hello-world/hello.rt")));
pub static VAULT: LazyLock<Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../../../examples/vault/vault.rt")));
pub static POLICY: LazyLock<Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../../../examples/rwa/policy.rt")));
pub static RWA: LazyLock<Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../../../examples/rwa/rwa.rt")));
pub static INVOICE: LazyLock<Vec<u8>> =
    LazyLock::new(|| checked(include_str!("../../../../../examples/invoice/invoice.rt")));
pub static MEMBERSHIP: LazyLock<Vec<u8>> = LazyLock::new(|| {
    checked(include_str!(
        "../../../../../examples/membership/membership.rt"
    ))
});
pub static COLLECTIBLE: LazyLock<Vec<u8>> = LazyLock::new(|| {
    checked(include_str!(
        "../../../../../examples/collectible/collectible.rt"
    ))
});
pub static SHIPPING: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let bytes = checked(include_str!("../../../../../examples/shipping/shipping.rt"));
    if let Some(path) = std::env::var_os("RATTLE_SHIPPING_WASM") {
        let requested = std::fs::read(path).unwrap();
        assert_eq!(
            bytes, requested,
            "demo must use the verified shipping artifact"
        );
        requested
    } else {
        bytes
    }
});

pub static CREDITS: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let bytes = checked(include_str!("../../../../../examples/credits/credits.rt"));
    if let Some(path) = std::env::var_os("RATTLE_CREDITS_WASM") {
        let requested = std::fs::read(path).unwrap();
        assert_eq!(
            bytes, requested,
            "demo must use the verified credits artifact"
        );
        requested
    } else {
        bytes
    }
});

pub static PICKUP: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let bytes = checked(include_str!("../../../../../examples/pickup/pickup.rt"));
    if let Some(path) = std::env::var_os("RATTLE_PICKUP_WASM") {
        let requested = std::fs::read(path).unwrap();
        assert_eq!(
            bytes, requested,
            "demo must use the verified pickup artifact"
        );
        requested
    } else {
        bytes
    }
});
