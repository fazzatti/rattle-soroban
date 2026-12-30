//! Seed the input entries from the host. No setter in the guest can
//! supply the type of a required or lazily defaulted read during discovery.
mod guest {
    include!(concat!(env!("OUT_DIR"), "/values/inferred_get/guest.rs"));
}

use guest::{Directory, DirectoryClient};
use rattle_soroban::compile_unverified;
use soroban_sdk::{
    symbol_short,
    testutils::{Address as _, EnvTestConfig},
    vec, Address, Env, Vec,
};

#[test]
fn lazy_collection_defaults_and_required_owner_match_the_native_sdk() {
    let source = include_str!("inferred_get/guest.rt");
    let module = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let native = e.register(Directory, ());
    let compiled = e.register(module.wasm.as_slice(), ());
    let owner = Address::generate(&e);
    let ids = vec![&e, 17u32, 31u32];
    let empty = Vec::<u32>::new(&e);
    let exercise = |id: &Address| {
        let client = DirectoryClient::new(&e, id);
        let state = || {
            e.as_contract(id, || {
                let stats = e.storage().instance();
                (
                    stats.get::<_, u32>(&symbol_short!("MISSES")),
                    stats.get::<_, bool>(&symbol_short!("SEEN")),
                )
            })
        };
        e.as_contract(id, || {
            let entries = e.storage().persistent();
            entries.set(&1u32, &ids);
            entries.set(&2u32, &empty);
            entries.set(&3u32, &false);
        });

        // Present empty and nonempty collections both skip the callback.
        assert_eq!(client.ids(&1), ids);
        assert_eq!(client.ids(&2), empty);
        assert_eq!(state(), (None, None));
        assert_eq!(client.ids(&4), empty);
        assert_eq!(state(), (Some(1), None));
        assert_eq!(client.ids(&1), ids);
        assert_eq!(state(), (Some(1), None));
        assert_eq!(client.ids(&4), empty);
        assert_eq!(state(), (Some(2), None));

        // A present non-vector must fail decoding. A failed expect
        // must also roll back the marker written before the lookup.
        assert!(client.try_ids(&3).is_err());
        assert!(client.try_owner().is_err());
        assert_eq!(state(), (Some(2), None));
        e.as_contract(id, || e.storage().temporary().set(&1u32, &owner));
        assert_eq!(client.owner(), owner);
        assert_eq!(state(), (Some(2), Some(true)));

        // expect removes the lookup's outer Option only. A stored Void
        // satisfies the required lookup and returns the inner None.
        assert!(client.try_quota().is_err());
        for quota in [None, Some(0u32), Some(19u32)] {
            e.as_contract(id, || {
                e.storage().temporary().set(&symbol_short!("QUOTA"), &quota);
            });
            assert_eq!(client.quota(), quota);
        }
    };
    exercise(&native);
    exercise(&compiled);
}
