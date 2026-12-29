use super::Pair;
use soroban_sdk::{IntoVal, Val, Vec};

#[test]
fn differing_lengths_and_overflow_match_rust() {
    let p = Pair::new("duets");
    let values: &[&[u32]] = &[&[], &[1], &[2, 7, 0], &[0, 1, 2, 3], &[u32::MAX, u32::MAX]];
    for &a in values {
        for &b in values {
            let va = Vec::from_slice(p.env(), a);
            let vb = Vec::from_slice(p.env(), b);
            let total = a.iter().zip(b).try_fold(0u64, |sum, (&x, &y)| {
                sum.checked_add(u64::from(x) * u64::from(y))
            });
            match total {
                Some(t) => p.returns("subtotal", (&va, &vb), t),
                None => p.rejects("subtotal", (&va, &vb)),
            }
            let (mut l, mut r, mut s) = (0u32, 0u32, 0u32);
            for (x, y) in a
                .iter()
                .copied()
                .inspect(|_| l += 1)
                .filter(|&x| x > 0)
                .zip(b.iter().copied().inspect(|_| r += 1).filter(|&y| y > 1))
            {
                s = s.wrapping_add(x.wrapping_mul(y));
                if x == y {
                    break;
                }
            }
            p.returns("select", (&va, &vb), (s, l, r));
        }
    }
}

#[test]
fn a_missing_left_item_prevents_a_fallible_right_read() {
    let p = Pair::new("duets");
    let e = p.env();
    let extra: Vec<Val> = soroban_sdk::vec![e, 3u32.into_val(e), true.into_val(e)];
    let single = Vec::from_slice(e, &[7u32]);
    p.returns("subtotal", (&single, &extra), 21u64);
    // zip pulls the first iterator once more before observing the end
    // of the second one. The SDK has to decode this invalid element.
    p.rejects("subtotal", (&extra, &single));
}

#[test]
fn ordered_history_is_read_in_both_directions() {
    let p = Pair::new("duets");
    let values: &[&[i32]] = &[&[], &[1], &[i32::MIN, 0, i32::MAX], &[0, -5, 2]];
    for &a in values {
        for &b in values {
            let va = Vec::from_slice(p.env(), a);
            let vb = Vec::from_slice(p.env(), b);
            let step = |s: i32, n: &i32| s.wrapping_mul(7).wrapping_add(*n);
            let full = a.iter().chain(b);
            p.returns(
                "history",
                (&va, &vb),
                (full.clone().fold(0, step), full.rev().fold(0, step)),
            );
        }
    }
}

#[test]
fn inclusive_ends_and_borrowed_pairs_preserve_early_exits() {
    let p = Pair::new("duets");
    for n in [0u32, 1, 2, 3, u32::MAX] {
        let expected = match n {
            1 => (1u32, u32::MAX - 1),
            2 => (2, u32::MAX - 3),
            _ => (3, u32::MAX - 3),
        };
        p.returns("cutoff", (n,), expected);
        p.returns("last", (n, 2u32, 3u32), n.wrapping_add(13));
    }
}
