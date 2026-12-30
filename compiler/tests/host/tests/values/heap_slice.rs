//! Exercise ordinary alloc slice coercions on the same native and Wasm source.
#[expect(
    clippy::zero_repeat_side_effects,
    reason = "the guest must evaluate its repeat expression exactly once even for an empty slice"
)]
mod guest {
    include!(concat!(env!("OUT_DIR"), "/values/heap_slice/guest.rs"));
}
use guest::{BorrowedIds, BorrowedIdsClient};
use rattle_soroban::compile_unverified;
use soroban_sdk::{
    testutils::EnvTestConfig, vec, Bytes, BytesN, Env, Error, IntoVal, Symbol, Val, Vec,
};

#[test]
fn sdk_vector_slice_methods_snapshot_only_live_items() {
    let source = include_str!("heap_slice/guest.rt");
    let guest = compile_unverified(source).unwrap();
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    for id in [
        e.register(BorrowedIds, ()),
        e.register(guest.wasm.as_slice(), ()),
    ] {
        let client = BorrowedIdsClient::new(&e, &id);
        assert_eq!(
            client.collect_ids(&42, &false),
            (Vec::<u32>::new(&e), vec![&e, 7u32], 1)
        );
        for n in [0u32, u32::MAX] {
            assert_eq!(
                client.collect_ids(&n, &true),
                (vec![&e, n, 2], vec![&e, n, 2, n, 2, n, 2, 7], 1)
            );
            assert_eq!(
                client.observe(&n, &false),
                (true, true, true, 2, vec![&e, 1u32])
            );
            assert_eq!(
                client.observe(&n, &true),
                (true, true, false, 2, vec![&e, 1u32, n, 7])
            );
        }
    }
}

fn assert_nested_pages(e: &Env, id: &soroban_sdk::Address, compiler: &str) {
    use soroban_sdk::xdr::{ScErrorCode, ToXdr};
    use soroban_sdk::Map;

    let name = Symbol::new(e, "pages");
    let size = ScErrorCode::UnexpectedSize as u32;
    let tag = ScErrorCode::UnexpectedType as u32;
    let wrong = Val::from_u32(42).to_val();
    let mixed = vec![
        e,
        Bytes::from_slice(e, b"abc").to_val(),
        wrong,
        Bytes::from_slice(e, b"abcd").to_val(),
        Bytes::from_slice(e, b"abcde").to_val(),
    ]
    .to_val();
    for (page, index, state, value) in [
        (None, 0u32, 0, 0),
        (Some(wrong), 0, 1, 0),
        (Some(mixed), 4, 2, 0),
        (Some(mixed), 0, 3, size),
        (Some(mixed), 1, 3, tag),
        (Some(mixed), 2, 5, u32::from_be_bytes(*b"abcd")),
        (Some(mixed), 3, 3, size),
    ] {
        let mut raw = Map::<u32, Val>::new(e);
        if let Some(page) = page {
            raw.set(1, page);
        }
        let got: (u32, u32, u32) = e.invoke_contract(id, &name, (raw.to_val(), index).into_val(e));
        assert_eq!(got, (0x01020304, state, value), "{compiler} cell {index}");

        // A failed conversion is recoverable. The stored map must retain
        // all the original opaque words alongside the new, valid page.
        raw.set(7, vec![e, Bytes::from_slice(e, &[1, 2, 3, 4])].to_val());
        let saved: Map<u32, Val> =
            e.as_contract(id, || e.storage().instance().get(&77u64).unwrap());
        assert_eq!(saved.to_xdr(e), raw.to_xdr(e), "{compiler} stored page");
    }
}

#[test]
fn slice_extensions_allocate_one_guest_handle_per_pushed_scalar() {
    let guest = compile_unverified(include_str!("wire/storage_order.rt")).unwrap();
    let reference =
        std::env::var_os("RATTLE_STORAGE_ORDER_WASM").map(|p| ("rustc", std::fs::read(p).unwrap()));
    for (compiler, bytes) in std::iter::once(("Rattle", guest.wasm)).chain(reference) {
        let e = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        let id = e.register(bytes.as_slice(), ());
        assert_nested_pages(&e, &id, compiler);
        let unit = 2u64 << 32;
        let octets = Symbol::new(&e, "octets");
        let edits = Symbol::new(&e, "edits");
        for word in [
            0u32,
            0x007f80ff,
            0xff000100,
            0x1234abcd,
            0x80fefa80,
            u32::MAX,
        ] {
            let bytes = word.to_be_bytes();
            let row = (!word.rotate_left(8)).to_be_bytes();
            let raw = Bytes::from_array(&e, &bytes);
            let fixed = BytesN::from_array(&e, &row);
            let got: (u32, u32, u32, u32, u32) =
                e.invoke_contract(&id, &octets, (&raw, &fixed).into_val(&e));
            assert_eq!(
                got,
                (
                    u32::from_be_bytes([bytes[0], bytes[1], row[2], row[3]]),
                    u32::from_le_bytes([row[0], row[1], bytes[2], bytes[3]]),
                    u32::from_be_bytes([row[0], bytes[3], row[3], bytes[0]]),
                    word.swap_bytes(),
                    u32::from(row[0].wrapping_add(1))
                ),
                "{compiler} byte width {word:#x}"
            );
            let got: (Bytes, BytesN<4>) = e.invoke_contract(&id, &edits, (raw, fixed).into_val(&e));
            let masked = !bytes[3].wrapping_shl(1);
            let expected = [
                row[0].wrapping_shl(2) | 3,
                bytes[0],
                masked,
                bytes[2],
                bytes[3],
                bytes[0].wrapping_shl(1),
                row[3].wrapping_shl(3),
            ];
            let mut updated = row;
            updated[2] = masked.wrapping_shl(3) ^ 0x5a;
            assert_eq!(
                got,
                (
                    Bytes::from_array(&e, &expected),
                    BytesN::from_array(&e, &updated)
                ),
                "{compiler} byte writes {word:#x}"
            );
        }
        let rows = Symbol::new(&e, "byte_rows");
        for n in 1u32..=4 {
            let got: (bool, bool, Bytes, Bytes, u64, u64, u64) =
                e.invoke_contract(&id, &rows, (n,).into_val(&e));
            let page = &[7u8, 9, 17, 33][1..n as usize];
            let mut expected = page.to_vec();
            expected.extend_from_slice(b"ab\x00\xff");
            // Each SDK byte extension allocates exactly one object,
            // even for the empty slice. The left snapshot never changes.
            assert_eq!(
                got,
                (
                    true,
                    true,
                    Bytes::from_slice(&e, page),
                    Bytes::from_slice(&e, &expected),
                    unit,
                    unit,
                    unit
                ),
                "{compiler} n={n}"
            );
        }
        for bad in [0u32, 5, u32::MAX] {
            assert!(
                e.try_invoke_contract::<Val, Error>(&id, &rows, (bad,).into_val(&e))
                    .is_err(),
                "{compiler} n={bad}"
            );
        }
        let capture = Symbol::new(&e, "captures");
        for n in [0u32, 63, u32::MAX] {
            let got: (u64, u64, u64, u64, Bytes, Bytes, Bytes, u32) =
                e.invoke_contract(&id, &capture, (n,).into_val(&e));
            let row = Bytes::from_array(&e, &[n as u8, 2]);
            assert_eq!(
                got,
                (unit, unit, unit, 3 * unit, row.clone(), row.clone(), row, 3),
                "{compiler} private captures n={n}"
            );
        }

        let construct = Symbol::new(&e, "construct");
        for n in [0u32, u32::MAX] {
            let got: (u64, u64, u64, u64, bool, u64, u64) =
                e.invoke_contract(&id, &construct, (n,).into_val(&e));
            // Two independent bulk allocations, two builds with one
            // allocation plus two pushes each, two no-op extensions,
            // then a different empty-array operation (allocate + append).
            assert_eq!(
                got,
                (unit, unit, 3 * unit, 3 * unit, true, 2 * unit, unit),
                "{compiler} n={n}"
            );
        }
        let method = Symbol::new(&e, "extension");
        for (n, last) in [(0u32, 51), (1, 7), (2, 9), (3, 31)] {
            let got: (bool, bool, u64, u32, u32) =
                e.invoke_contract(&id, &method, (n,).into_val(&e));
            // Five pushes, no intermediate suffix Vec, and the same
            // VecObject tag throughout. Guest handles increment by two.
            assert_eq!(
                got,
                (true, n == 0, 10u64 << 32, 5 + n, last),
                "{compiler} n={n}"
            );
        }
        assert!(
            e.try_invoke_contract::<Val, Error>(&id, &method, (4u32,).into_val(&e))
                .is_err(),
            "{compiler} out of range"
        );
    }
}
