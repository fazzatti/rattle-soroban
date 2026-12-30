//! Type inference for a small inventory index, shared between the SDK
//! and direct Wasm. The order counter makes duplicated operands visible.
mod guest {
    include!(concat!(env!("OUT_DIR"), "/values/inferred/guest.rs"));
}
use guest::{Bins, BinsClient};
use rattle_soroban::compile_unverified;
use soroban_sdk::{testutils::EnvTestConfig, Env};

#[test]
fn sdk_bins_keep_the_first_edit_type_and_effect_order() {
    let source = include_str!("inferred/guest.rt");
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    for contract in [e.register(Bins, ()), e.register(module.wasm.as_slice(), ())] {
        let client = BinsClient::new(&e, &contract);
        for (id, amount) in [(0, i64::MIN), (27, 8), (u32::MAX, i64::MAX)] {
            assert_eq!(client.receive(&id, &amount), (id, amount, 123, 1));
            assert_eq!(client.restock(&id, &amount), (id, amount, 1, amount));
            assert_eq!(client.batches(&id, &amount), (id, amount, 3, 10));
        }
    }
}
