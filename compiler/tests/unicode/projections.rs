//! The full table is independently checked against the pinned toolchain
//! in generator.rs. Compare every possible projection with that exact
//! representation, including directory aliases and the guest's search.
use super::{Packed, Unicode};

pub(super) fn size(p: &Packed) -> usize {
    p.ascii.len()
        + p.groups.len()
        + p.pages.len()
        + p.bounds.len()
        + p.runs.len()
        + p.pairs.len()
        + p.deltas.len()
        + p.expansions.len()
}

fn word(bytes: &[u8], i: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[i], bytes[i + 1]]))
}

// Follow the actual comparison of encoded run words to the padded
// target. Read both ends of the directory interval as guest offsets.
// Count probes and the branches that jump over an else clause.
fn lookup(p: &Packed, at: u8, local: usize) -> (u8, (usize, usize)) {
    assert_eq!(at % 2, 0);
    let offset = usize::from(at);
    let mut lo = word(&p.bounds, offset);
    let mut hi = word(&p.bounds, offset + 2);
    let bits = 16 - p.page_bits;
    let mask = (1usize << bits) - 1;
    let target = (local << bits) | mask;
    assert!(lo < hi && word(&p.runs, lo * 2) <= mask);
    let mut probes = 0;
    let mut turns = 0;
    while hi - lo > 1 {
        probes += 1;
        let mid = (lo + hi) / 2;
        if word(&p.runs, mid * 2) <= target {
            turns += 1;
            lo = mid;
        } else {
            hi = mid;
        }
    }
    assert!(probes <= 8);
    let pair = word(&p.runs, lo * 2) & mask;
    (p.pairs[2 * pair + (local & 1)], (probes, turns))
}

pub(super) fn check() {
    let full = Unicode::Properties.packed(u8::MAX);
    for mask in 0..=u8::MAX {
        let p = Unicode::Properties.packed(mask);
        assert!(size(p) <= size(full));
        match mask {
            2 => assert_eq!(size(p), 1099),
            64 => assert_eq!(size(p), 5229),
            192 => assert_eq!(size(p), 5271),
            _ => {}
        }
        assert!(p.deltas.is_empty() && p.expansions.is_empty());
        assert_eq!(p.end, full.end);
        assert_eq!(p.tail, full.tail & mask);
        assert_eq!(p.ascii, full.ascii.map(|b| b & mask));
        assert_eq!(p.page_bits, full.page_bits);
        assert_eq!(p.group_bits, full.group_bits);
        assert_eq!(p.groups.len(), full.groups.len());
        let width = 1usize << p.group_bits;
        let page = 1usize << p.page_bits;
        assert!(p.groups.len() * width * page >= p.end as usize);
        // Each directory position is visited. Repeated references to
        // the same two physical pages give the same observations for
        // every offset, so only decode each distinct pair once.
        let mut seen = [None; 256];
        for (&old, &new) in full.groups.iter().zip(&p.groups) {
            assert_eq!(usize::from(old) % width, 0);
            assert_eq!(usize::from(new) % width, 0);
            for j in 0..width {
                let a = full.pages[usize::from(old) | j];
                let b = p.pages[usize::from(new) | j];
                if let Some(previous) = seen[usize::from(a)].replace(b) {
                    assert_eq!(b, previous);
                    continue;
                }
                for local in 0..page {
                    let (before, original) = lookup(full, a, local);
                    let (after, projected) = lookup(p, b, local);
                    assert_eq!(
                        after,
                        before & mask,
                        "mask {mask:#x}, page {a}, offset {local}"
                    );
                    assert!(
                        projected <= original,
                        "costlier mask {mask:#x}, page {a}, offset {local}"
                    );
                }
            }
        }
        for table in [Unicode::Sigma, Unicode::Lower, Unicode::Upper] {
            assert!(std::ptr::eq(table.packed(mask), table.packed(u8::MAX)));
        }
    }
    eprintln!("Checked all 256 Unicode property masks and search paths against the full table");
}
