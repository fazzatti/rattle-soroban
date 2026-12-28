//! Borrowed rows, flat buffers, checked boundaries and chunks.
use super::Pair;

const EDGES: [u32; 7] = [0, 1, 2, 3, 4, 5, u32::MAX];
const DATA: [(u32, u32); 4] = [(1, 0), (5, 7), (u32::MAX, 0), (1, u32::MAX)];

#[test]
fn checked_and_required_boundaries_keep_their_distinct_failures() {
    let p = Pair::new("mosaic");
    for (a, b) in DATA {
        for n in EDGES {
            let i = n as usize;
            let mut row = [a, b, 5, 7];
            if n <= 4 {
                let prefix = &[a, b, 2, 3][..i];
                let head = prefix.get(1).copied();
                let tail = i.checked_sub(2).map(|k| prefix[k]);
                p.returns(
                    "fit",
                    (a, b, n),
                    (head, tail, (n == 3).then_some(a ^ b ^ 2)),
                );
                p.returns(
                    "cut",
                    (a, b, n),
                    (
                        row[..i].last().copied().unwrap_or(0),
                        row[i..].first().copied().unwrap_or(0),
                    ),
                );
                p.returns(
                    "checked",
                    (a, b, n),
                    Some((if i > 0 { a } else { 0 }) ^ (if i < 4 { 7u32 } else { 0 })),
                );
                row[..i].reverse();
                row[i..].reverse();
            } else {
                p.rejects("fit", (a, b, n));
                p.rejects("cut", (a, b, n));
                p.returns("checked", (a, b, n), Option::<u32>::None);
            }
            p.returns("join", (a, b, n), (row[2], row[3], row[0], row[1]));
        }
    }
}

#[test]
fn fixed_size_views_and_mutable_projections_keep_each_index() {
    let p = Pair::new("mosaic");
    for (a, b) in DATA {
        p.returns(
            "edges",
            (a, b),
            (a.wrapping_add(2), 2u32, 3u32, b.wrapping_sub(3)),
        );
        p.returns("halves", (a, b), (3u32, a ^ 3, b ^ 7, 7u32));
        for c in EDGES {
            p.returns("grid", (a, b, c), (a ^ c, a ^ b, b ^ c, c ^ a));
            p.returns("flat", (a, b, c, 7u32), (7u32, c, b, a));
        }
    }
}

#[test]
fn sliding_windows_and_remainders_cover_width_zero_and_wasm_usize_max() {
    let p = Pair::new("mosaic");
    for (a, b) in DATA {
        p.rejects("slides", (a, b, 0u32));
        p.rejects("blocks", (a, b, 0u32));
        for n in &EDGES[1..] {
            let width = *n as usize;
            let four = [a, 7, 3, b];
            let sum = four[..5usize.saturating_sub(width)]
                .iter()
                .fold(0u32, |s, x| s.wrapping_add(*x));
            p.returns(
                "slides",
                (a, b, *n),
                (sum, a.abs_diff(7) ^ 4 ^ b.abs_diff(3)),
            );
            let row = [a, 7, b];
            let forward = (0..3)
                .step_by(width)
                .fold(0u32, |s, i| s.rotate_left(1) ^ row[i]);
            let reverse = (0..3).step_by(width).fold(0u32, |s, i| {
                s.rotate_left(1) ^ row[(3usize - i).saturating_sub(width)]
            });
            let r = 3 % width;
            p.returns(
                "blocks",
                (a, b, *n),
                (
                    forward,
                    reverse,
                    row[..r].last().copied().unwrap_or(0),
                    row[3 - r..].first().copied().unwrap_or(0),
                ),
            );
        }
    }
}

#[test]
fn mutable_chunks_write_through_only_their_disjoint_partition() {
    let p = Pair::new("mosaic");
    for (a, b) in DATA {
        p.rejects("full", (a, b, 0u32));
        p.rejects("stamp", (a, b, 0u32));
        p.rejects("extra", (a, b, 0u32));
        for &n in &EDGES[1..] {
            let width = n as usize;
            let mut exact = [a, 11, b];
            let mut row = [a, 11, b];
            for (i, v) in row.iter_mut().enumerate() {
                if i % width == 0 {
                    *v ^= 1;
                }
                if i == 0 || (3 - i) % width == 0 {
                    *v ^= 2;
                }
                if i % width == 0 && width <= 3 - i {
                    exact[i] ^= 4;
                }
                if (3 - i) % width == 0 {
                    exact[i] ^= 8;
                }
            }
            p.returns("full", (a, b, n), (exact[0], exact[1], exact[2]));
            p.returns("stamp", (a, b, n), (row[0], row[1], row[2]));
            let mut row = [a, 11, b];
            let rem = 3 % width;
            row[..rem].reverse();
            row[3 - rem..].fill(5);
            let x = row[1] ^ row[2];
            p.returns(
                "extra",
                (a, b, n),
                (x, row[1], row[2], row[2].wrapping_add(x)),
            );
        }
    }
}

#[test]
fn ascii_case_and_whitespace_remain_byte_operations() {
    let p = Pair::new("mosaic");
    for x in [b'A', b'a', 0, 9, 11, 12, 32, 128, 255] {
        for y in [b'z', b'Z', 10, 13, 32, 127, 255] {
            let row = [x, 9, y];
            let args = (x as u32, y as u32);
            p.returns(
                "text",
                args,
                (
                    x < 128 && y < 128,
                    x.eq_ignore_ascii_case(&b'a') && y.eq_ignore_ascii_case(&b'z'),
                    row.trim_ascii_start().len() as u32,
                    row.trim_ascii_end().len() as u32,
                    row.trim_ascii().len() as u32,
                ),
            );
            p.returns(
                "case",
                args,
                (
                    x.to_ascii_uppercase() as u32,
                    y.to_ascii_uppercase() as u32,
                    x.to_ascii_lowercase() as u32,
                    y.to_ascii_lowercase() as u32,
                ),
            );
        }
    }
}
