//! Derive the guest representation from the same pinned bytes that the
//! verifier reads independently. Packing runs once per used table in the
//! compiler. There is no guest startup work or decompression buffer.
use super::Unicode;
use std::sync::OnceLock;

pub(crate) struct Packed {
    pub ascii: [u8; 128],
    pub page_bits: u32,
    pub group_bits: u32,
    pub end: u32,
    pub tail: u8,
    pub groups: Vec<u8>,
    pub pages: Vec<u8>,
    pub bounds: Vec<u8>,
    pub runs: Vec<u8>,
    pub pairs: Vec<u8>,
    pub deltas: Vec<u8>,
    pub expansions: Vec<u8>,
}

// First occurrence wins, including when several pages have identical
// contents. All indexes must fit the specified layout on a Unicode update.
fn intern<T: Eq>(rows: &mut Vec<T>, item: T) -> u8 {
    let i = rows.iter().position(|row| *row == item).unwrap_or_else(|| {
        rows.push(item);
        rows.len() - 1
    });
    u8::try_from(i).unwrap()
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

#[derive(Default)]
struct Cases {
    delta: Vec<i32>,
    extra: Vec<[u16; 4]>,
}

impl Cases {
    // A high bit distinguishes expansions from single-scalar translations.
    // Put the length last so the guest slot is also the u16 element number.
    fn index(&mut self, table: Unicode, code: u32) -> u8 {
        if code < 1 << 31 {
            intern(&mut self.delta, code as i32 - 0x110000)
        } else {
            let offset = (code & 0x7fff_ffff) as usize;
            let row = &table.expansions()[offset..offset + 16];
            let values = [4, 8, 12, 0].map(|i| u16::try_from(word(&row[i..])).unwrap());
            128 | intern(&mut self.extra, values)
        }
    }
}

impl Unicode {
    pub(crate) fn packed(self, property_mask: u8) -> &'static Packed {
        // Project only property flags. Sigma categories, case deltas and
        // expansion indices are independent of the caller's property use.
        static PROPERTIES: [OnceLock<Packed>; 256] = [const { OnceLock::new() }; 256];
        static TABLES: [OnceLock<Packed>; 4] = [const { OnceLock::new() }; 4];
        let (slot, mask) = if self == Unicode::Properties {
            (&PROPERTIES[usize::from(property_mask)], property_mask)
        } else {
            (&TABLES[self as usize], u8::MAX)
        };
        slot.get_or_init(|| Packed::new(self, mask))
    }
}

// Mirror the unsigned midpoint search in backend/unicode.rs for a
// predecessor at index i. Both arms update one local. The high half
// takes the extra branch over else on the pinned interpreter. A full
// iteration always costs more than eight such branches, the maximum
// number of probes on these pages, so compare the pair lexicographically.
fn path(mut len: usize, mut i: usize) -> (usize, usize) {
    let (mut probes, mut high) = (0, 0);
    while len > 1 {
        let mid = len / 2;
        probes += 1;
        if i < mid {
            len = mid;
        } else {
            i -= mid;
            len -= mid;
            high += 1;
        }
    }
    (probes, high)
}

fn page_runs(page: &[u8], mask: u8) -> Vec<(u16, [u8; 2])> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < page.len() {
        // Derive the original boundaries first. A pair accounts for
        // alternating case mappings as well as constant spans.
        let mut pair = [page[start]; 2];
        if start + 1 < page.len() && page.get(start + 2) != page.get(start + 1) {
            pair[(start + 1) & 1] = page[start + 1];
        }
        runs.push((start as u16, pair.map(|v| v & mask)));
        start += 1;
        while start < page.len() && page[start] == pair[start & 1] {
            start += 1;
        }
    }
    if mask != u8::MAX {
        // Only remove boundaries. Every position in each original run
        // therefore reaches the same projected run as its first point.
        // Keep all original boundaries if even one path gets costlier.
        let mut shorter = runs.clone();
        shorter.dedup_by_key(|(_, pair)| *pair);
        if shorter.len() < runs.len()
            && runs.iter().enumerate().all(|(i, (start, _))| {
                let j = shorter.partition_point(|(base, _)| base <= start) - 1;
                path(shorter.len(), j) <= path(runs.len(), i)
            })
        {
            return shorter;
        }
    }
    runs
}

impl Packed {
    fn new(table: Unicode, mask: u8) -> Self {
        // A page holds 2^page_bits code points. A directory group contains
        // 2^group_bits pages. Choose widths that keep both directory levels
        // byte-sized and each page's binary search at eight probes or less.
        let (page_bits, group_bits) = match table {
            Unicode::Properties => (10, 4),
            Unicode::Sigma => (11, 4),
            Unicode::Lower => (9, 3),
            Unicode::Upper => (8, 3),
        };
        let ascii =
            std::array::from_fn(|i| u8::try_from(table.lookup(i as u32, 0)).unwrap() & mask);
        let (bytes, stride) = table.ranges();
        let mut cases = Cases::default();
        let mut values = Vec::new();
        let mut tail = 0;
        for range in bytes.chunks_exact(stride) {
            let key = word(range);
            let (start, next) = if stride == 4 {
                (key >> 8, key as u8)
            } else {
                (key, cases.index(table, word(&range[4..])))
            };
            values.resize(start as usize, tail);
            tail = next;
        }
        // Beyond the last transition, cases are identity mappings and
        // properties are constant. ASCII is served by a direct byte load.
        assert!(cases.delta.len() <= 128 && cases.extra.len() <= 128);
        assert!(cases.delta.is_empty() || cases.delta[tail as usize] == 0);
        let end = values.len() as u32;
        let padded = values.len().next_multiple_of(1 << (page_bits + group_bits));
        values.resize(padded, tail);
        let first = values[128];
        values[..128].fill(first);

        // Project each distinct source page once. Two pages may then
        // coincide, but neither directory nor the pair set can grow.
        let mut source = Vec::new();
        let mut ids: Vec<_> = values
            .chunks_exact(1 << page_bits)
            .map(|page| intern(&mut source, page))
            .collect();
        let mut unique = Vec::new();
        let offsets: Vec<_> = source
            .into_iter()
            .map(|page| {
                intern(&mut unique, page_runs(page, mask))
                    .checked_mul(2)
                    .unwrap()
            })
            .collect();
        for id in &mut ids {
            *id = offsets[*id as usize];
        }
        let mut groups = Vec::new();
        let directory = ids
            .chunks_exact(1 << group_bits)
            .map(|group| {
                intern(&mut groups, group)
                    .checked_mul(1 << group_bits)
                    .unwrap()
            })
            .collect();

        let mut pairs = Vec::new();
        let mut runs = Vec::new();
        let mut bounds = vec![0, 0];
        // Adjacent u16 bounds supply both ends of each page's run list.
        for page in unique {
            for (start, pair) in page {
                let id = u16::from(intern(&mut pairs, pair));
                let bits = 16 - page_bits;
                assert!(id < 1 << bits);
                runs.extend(((start << bits) | id).to_le_bytes());
            }
            bounds.extend(u16::try_from(runs.len() / 2).unwrap().to_le_bytes());
        }
        Self {
            ascii,
            page_bits,
            group_bits,
            end,
            tail: tail & mask,
            groups: directory,
            pages: groups.concat(),
            bounds,
            runs,
            pairs: pairs.into_iter().flatten().collect(),
            deltas: cases.delta.into_iter().flat_map(i32::to_le_bytes).collect(),
            expansions: cases
                .extra
                .into_iter()
                .flatten()
                .flat_map(u16::to_le_bytes)
                .collect(),
        }
    }
}
