//! Recognize complete Unicode scalars from each suffix of a fixed word.
//! An invalid byte terminates a nonempty malformed chunk. A missing byte
//! after an otherwise well-formed prefix gives a truncated chunk.
use super::*;

// Inclusive lead interval, inclusive second-byte interval, scalar width.
// Later continuation bytes are always in 80..=BF.
const SCALARS: [(u8, u8, u8, u8, usize); 8] = [
    (0xc2, 0xdf, 0x80, 0xbf, 2),
    (0xe0, 0xe0, 0xa0, 0xbf, 3),
    (0xe1, 0xec, 0x80, 0xbf, 3),
    (0xed, 0xed, 0x80, 0x9f, 3),
    (0xee, 0xef, 0x80, 0xbf, 3),
    (0xf0, 0xf0, 0x90, 0xbf, 4),
    (0xf1, 0xf3, 0x80, 0xbf, 4),
    (0xf4, 0xf4, 0x80, 0x8f, 4),
];

fn contains(b: &Int, lo: u8, hi: u8) -> Bool {
    Bool::and(&[b.ge(u32::from(lo)), b.le(u32::from(hi))])
}

pub(super) fn status(word: &Int, n: usize) -> Int {
    // DecodeLe builds the word as a sum of byte multiples. Stay in
    // integer arithmetic so partial inputs can use that relation directly.
    let data = [0, 8, 16, 24].map(|i| word.div(1u32 << i).modulo(256));
    // A complete scalar inherits the status immediately after it. The
    // empty suffix is success. Only suffixes within the exact input can
    // complete a scalar; a wider well-formed sequence is truncated.
    let mut suffix = vec![Int::from(4 * n as u32); n + 1];
    for i in (0..n).rev() {
        let error = |len: usize| Int::from((4 * i + len) as u32);
        let mut result = contains(&data[i], 0, 0x7f).ite(&suffix[i + 1], &error(1));
        for (lo, hi, first, last, width) in SCALARS {
            let mut rest = suffix.get(i + width).cloned().unwrap_or_else(|| error(0));
            for j in (1..width.min(n - i)).rev() {
                let (a, b) = if j == 1 { (first, last) } else { (0x80, 0xbf) };
                rest = contains(&data[i + j], a, b).ite(&rest, &error(j));
            }
            result = contains(&data[i], lo, hi).ite(&rest, &result);
        }
        suffix[i] = result;
    }
    suffix.swap_remove(0)
}
