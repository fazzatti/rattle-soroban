//! After any successful cut, future offsets are relative to the remainder.
//! On failure, the next cut still sees the full previous interval.
use super::Pair;
const POINTS: [u32; 7] = [0, 1, 2, 3, 4, 5, u32::MAX];

#[test]
fn alternating_front_and_back_uses_remaining_length() {
    let p = Pair::new("offcuts");
    for i in POINTS {
        for j in POINTS {
            let values = [2u32, 3, 5, 7];
            let mut rest = &values[..];
            let left = if i <= 4 {
                rest = &rest[i as usize..];
                i
            } else {
                9
            };
            let right = if j as usize <= rest.len() {
                let n = rest.len() as u32 - j;
                rest = &rest[..j as usize];
                n
            } else {
                9
            };
            let x = rest.first().copied().unwrap_or(0);
            let y = if rest.len() >= 2 {
                rest[rest.len() - 1]
            } else {
                0
            };
            p.returns(
                "shared",
                (i, j),
                (left, right, x, y, rest.len().saturating_sub(2) as u32),
            );
            if i > 3 {
                p.rejects("trim", (i, j));
            } else {
                let width = if j < i { j + 1 } else { 4 };
                let n = if width == 4 { i } else { i - width };
                let last = if n == 0 { 0 } else { 10 + 2 * i };
                p.returns("trim", (i, j), (width, n.saturating_sub(1), last));
            }
        }
    }
}

#[test]
fn exclusive_pieces_remember_their_absolute_locations() {
    let p = Pair::new("offcuts");
    for i in POINTS {
        for j in POINTS {
            let mut row = [3u32, 5, 7, 9];
            let from = if i < 4 { i as usize + 1 } else { 0 };
            let n = (4 - from).min(j as usize);
            row[..from].reverse();
            row[from + n..].fill(0);
            if n > 0 {
                row[from] += 1;
            }
            if n > 1 {
                row[from + n - 1] += 2;
            }
            p.returns("both", (i, j), (row[0], row[1], row[2], row[3], n as u32));
            p.returns("inside", (i, j, u32::MAX), (j, i ^ j, i));
        }
    }
}
