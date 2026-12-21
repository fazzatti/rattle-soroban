//! Round-trip real guest calls through the pinned Soroban host. The probe
//! module deliberately includes the low-level memory API, so it is built
//! with the unverified compiler path. Verified programs have separate tests.
#[path = "../../support/catalog.rs"]
mod host;

mod probe {
    mod accounts;
    mod buffers;
    mod collections;
    mod context;
    mod curves;
    mod delegates;
    mod integers;
    mod ledger;
    mod permutations;
    mod random;
    mod signatures;
}

use rattle_soroban::compile_unverified;
use soroban_sdk::{testutils::EnvTestConfig, Address, Env, IntoVal, Symbol, TryFromVal, Val, Vec};
use std::{env, fs, path::PathBuf, sync::LazyLock};

static WASM: LazyLock<std::vec::Vec<u8>> = LazyLock::new(|| {
    let (source, table) = host::catalog();
    assert_eq!(table.len(), 200);
    if let Some(dir) = env::var_os("RATTLE_HOST_COVERAGE") {
        let names = host::API
            .iter()
            .filter(|i| i.0 != "t")
            .map(|i| format!("{}\n", i.2))
            .collect::<String>();
        fs::write(PathBuf::from(dir).join("expected"), names).unwrap();
    }
    compile_unverified(&source).unwrap().wasm
});

struct Guest {
    env: Env,
    id: Address,
}

impl Guest {
    fn new() -> Self {
        let env = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let id = env.register(WASM.as_slice(), ());
        Self { env, id }
    }

    fn method(&self, name: &str) -> Symbol {
        let i = host::API
            .iter()
            .position(|f| f.0 != "t" && f.2 == name)
            .unwrap();
        Symbol::new(&self.env, &format!("h{i}"))
    }

    fn call<T: TryFromVal<Env, Val>>(&self, name: &str, args: impl IntoVal<Env, Vec<Val>>) -> T {
        let result =
            self.env
                .invoke_contract(&self.id, &self.method(name), args.into_val(&self.env));
        observed(name);
        result
    }
}

// Only mark a method after its guest call returns or an intentional contract
// error has been checked. A failed test also fails the entire coverage run.
fn observed(name: &str) {
    if let Some(dir) = env::var_os("RATTLE_HOST_COVERAGE") {
        fs::write(PathBuf::from(dir).join("seen").join(name), []).unwrap();
    }
}
