use soroban_sdk::{contract, contractimpl, vec, Env, Vec};

pub mod rates {
    soroban_sdk::contractimport!(
        file = "../parity/files/rates.wasm",
        sha256 = "a1423e75eff8f2ab5c019b660427fb111ed91d6e39329c86edea56290c1d0086"
    );
}

#[contract]
pub struct Desk;

#[contractimpl]
impl rates::Contract for Desk {
    fn quote(_env: Env, n: u32) -> rates::Quote {
        rates::Quote {
            local: n,
            remote: n.saturating_add(3),
        }
    }

    fn row(env: Env, n: u32) -> Vec<u32> {
        vec![&env, n, n.saturating_add(3)]
    }

    fn cap(_env: Env, n: u32) -> u32 {
        n.min(17)
    }
}
