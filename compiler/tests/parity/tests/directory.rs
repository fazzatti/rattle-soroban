//! Rust ordering and lexical captures are tested against independent hosts
//! and a concrete native expectation, including short and object symbols.
use super::Pair;
use soroban_sdk::{testutils::Address as _, Address, Bytes, BytesN, Map, Symbol, Vec};

#[test]
fn symbol_order_uses_characters_and_prefixes() {
    let p = Pair::new("directory");
    let e = p.env();
    let symbols = [
        "",
        "0",
        "00",
        "09",
        "9",
        "A",
        "AA",
        "Z",
        "_",
        "_Z",
        "a",
        "z",
        "AZ_0z11a9",
        "AZ_0z11a90",
        "AZ_0zzzzzz",
    ];
    for a in symbols {
        for b in symbols {
            p.returns(
                "compare",
                (Symbol::new(e, a), Symbol::new(e, b)),
                (a < b, a == b, a > b),
            );
        }
    }
}

#[test]
fn addresses_and_byte_arrays_preserve_their_lexicographic_order() {
    let p = Pair::new("directory");
    let e = p.env();
    let accounts = [Address::generate(e), Address::generate(e)];
    for a in &accounts {
        for b in &accounts {
            p.returns("by_address", (a, b), (a <= b, a > b));
        }
    }
    let samples = [0u32, 1, 255, 256, 65_535, u32::MAX];
    for a in samples {
        for b in samples {
            let key = |x: u32| BytesN::from_array(e, &x.to_be_bytes());
            let expected = if a <= b { b"first".as_slice() } else { b"last" };
            p.returns("labels", (key(a), key(b)), Bytes::from_slice(e, expected));
        }
    }
}

#[test]
fn container_and_tuple_order_compare_values_before_length() {
    let p = Pair::new("directory");
    let e = p.env();
    let sample = [
        vec![],
        vec![0i32],
        vec![-1, 2],
        vec![-1, 2, 3],
        vec![i32::MIN, i32::MAX],
    ];
    for a in &sample {
        for b in &sample {
            let map = |xs: &[i32]| {
                let mut out = Map::new(e);
                for (i, x) in xs.iter().enumerate() {
                    out.set(*x, i as u32);
                }
                out
            };
            let (i, j) = (map(a), map(b));
            p.returns(
                "prefer",
                (Vec::from_slice(e, a), Vec::from_slice(e, b), &i, &j),
                (a < b, i >= j),
            );
        }
    }
    for (x, y) in [(0i32, u32::MAX), (-1, 2), (7, 3), (i32::MAX, 8)] {
        for (k, r) in [(0i32, u32::MAX), (0, 8), (-1, 2), (7, 4)] {
            p.returns("keys", (x, k, y, r), ((x, y) < (k, r), (x, y) > (k, r)));
        }
    }
}

#[test]
fn borrowed_updates_commit_only_when_both_sides_fit() {
    let p = Pair::new("directory");
    for a in [0u32, 3, u32::MAX] {
        for b in [0u32, 1, u32::MAX - 1, u32::MAX] {
            for n in [0u32, 1, 3, u32::MAX] {
                let expected = match (a.checked_sub(n), b.checked_add(n)) {
                    (Some(x), Some(y)) => (x, y, true),
                    _ => (a, b, false),
                };
                p.returns("shift", (a, b, n), expected);
            }
        }
    }
}

#[test]
fn a_move_capture_is_initialized_once_and_uses_the_inferred_operand_width() {
    let p = Pair::new("directory");
    for last in [true, false] {
        p.returns(
            "indices",
            (last, 4u32, 7u32),
            if last { 7u32 } else { 4u32 },
        );
    }
    let adjusted = |x: i128| x.checked_mul(if x > 0 { 997 } else { 1000 });
    for a in [i128::MIN, -11, 0, 35, 1i128 << 80] {
        for b in [-1i128, 0, 17, i128::MAX] {
            match (adjusted(a), adjusted(b)) {
                (Some(x), Some(y)) => p.returns("deltas", (a, b), (x + 1, y + 2, 0i128)),
                _ => p.rejects("deltas", (a, b)),
            }
        }
    }
}
