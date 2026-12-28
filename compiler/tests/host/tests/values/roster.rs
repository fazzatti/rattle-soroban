//! Run one example as a native contract, as direct Wasm and, under
//! RATTLE_STORAGE_ORDER, as an independently optimized Rust guest.
#[path = "../../../../../examples/roster/lib.rs"]
mod guest;
use guest::{Roster, RosterClient};
use soroban_sdk::{testutils::EnvTestConfig, xdr::ToXdr, BytesN, Env, Vec};

#[test]
fn private_borrow_keys_preserve_search_order_rejections_and_operand_counts() {
    let source = include_str!("../../../../../examples/roster/lib.rs");
    let module = rattle_soroban::compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let rust = e.register(Roster, ());
    let a = RosterClient::new(&e, &rust);
    let optimized = std::env::var_os("RATTLE_ROSTER_WASM").map(|file| std::fs::read(file).unwrap());
    for wasm in std::iter::once(module.wasm).chain(optimized) {
        let direct = e.register(wasm.as_slice(), ());
        let b = RosterClient::new(&e, &direct);
        for values in [&[][..], &[3][..], &[1, 3, 3, 8, u32::MAX][..]] {
            let rows = Vec::from_slice(&e, values);
            let expected = e.crypto().sha256(&rows.clone().to_xdr(&e)).to_bytes();
            assert_eq!(a.fingerprint(&rows), expected);
            assert_eq!(b.fingerprint(&rows), expected);
            for id in [1, 2, 3, 7, 8, 9, u32::MAX] {
                let result = a.locate(&rows, &id);
                assert_eq!(b.locate(&rows, &id), result);
                let (hit, first, last, found, index, reads) = result;
                assert_eq!(reads, 1);
                assert_eq!(hit, values.contains(&id));
                assert_eq!(found, hit);
                assert_eq!(
                    first,
                    values.iter().position(|v| *v == id).map(|i| i as u32)
                );
                assert_eq!(
                    last,
                    values.iter().rposition(|v| *v == id).map(|i| i as u32)
                );
                if found {
                    assert_eq!(values[index as usize], id)
                } else {
                    assert_eq!(index as usize, values.partition_point(|v| *v < id))
                }
            }
            assert!(a.try_locate(&rows, &0).is_err());
            assert!(b.try_locate(&rows, &0).is_err());
        }
        for payload in [[0; 32], [0xff; 32], std::array::from_fn(|i| i as u8)] {
            let x = BytesN::from_array(&e, &payload);
            assert_eq!(a.typed(&x), x);
            assert_eq!(b.typed(&x), x);
        }
    }
}
