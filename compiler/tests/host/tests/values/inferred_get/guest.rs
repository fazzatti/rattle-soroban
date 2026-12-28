use soroban_sdk::{contract, contractimpl, symbol_short, Address, Env, Vec};

#[contract]
pub struct Directory;

#[contractimpl]
impl Directory {
    pub fn ids(e: Env, key: u32) -> Vec<u32> {
        let entries = e.storage().persistent();
        entries.get(&key).unwrap_or_else(|| {
            let stats = e.storage().instance();
            let name = symbol_short!("MISSES");
            let count: u32 = stats.get(&name).unwrap_or(0);
            stats.set(&name, &(count + 1));
            Vec::new(&e)
        })
    }

    pub fn owner(e: Env) -> Address {
        e.storage().instance().set(&symbol_short!("SEEN"), &true);
        e.storage().temporary().get(&1u32).expect("missing owner")
    }

    pub fn quota(e: Env) -> Option<u32> {
        e.storage()
            .temporary()
            .get(&symbol_short!("QUOTA"))
            .expect("missing quota")
    }
}
