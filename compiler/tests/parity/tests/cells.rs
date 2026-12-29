//! wasm32 pointers have a 32-bit wrapping byte offset. Host usize can
//! differ. Derive the expected values directly from the ABI inputs.
use super::Pair;

#[test]
fn initialized_copies_replace_the_whole_destination() {
    let p = Pair::new("cells");
    for n in [0u32, 1, 2, 7, 127, 255, 0x8000_0000, u32::MAX] {
        p.returns("cell", (n,), (n ^ 1, n, true));
        p.returns("copy", (n, 3u32), (n, 7u32, n));
        for i in [0u32, 1, 2, 4, 5, u32::MAX] {
            p.rejects("copy", (n, i));
        }
    }
}

#[test]
fn duplicate_elements_and_wrapping_positions_retain_their_identity() {
    let p = Pair::new("cells");
    for i in [
        0u32,
        1,
        2,
        3,
        4,
        5,
        0x4000_0000,
        0x8000_0001,
        0xc000_0004,
        u32::MAX,
    ] {
        if i < 4 {
            let within = if (1..3).contains(&i) {
                Some(i - 1)
            } else {
                None
            };
            p.returns("locate", (i,), (within, Some(i)));
        } else {
            p.rejects("locate", (i,));
        }
        let position = i & 0x3fff_ffff;
        for n in 0..=4u32 {
            p.returns("span", (i, n), (position < n, n == 0, true, position == 4));
        }
        p.rejects("span", (i, u32::MAX));
    }
}
