//! Treat predicate calls and their direction as observable behavior.
use super::Pair;

const VALUES: [u32; 4] = [0, 1, 7, u32::MAX];
const LIMITS: [u32; 6] = [0, 1, 2, 3, 4, u32::MAX];

fn fields(row: &[u32], n: u32, sep: u32, rev: bool) -> (u32, u32) {
    let mut widths = 0;
    let mut visited = 0;
    let mut remaining = row.len();
    let mut pieces = n;
    while pieces > 1 {
        let i = visited;
        if i == row.len() {
            break;
        }
        let value = if rev { row[row.len() - 1 - i] } else { row[i] };
        visited += 1;
        if value == sep {
            widths = widths * 10 + (remaining + i + 1 - row.len()) as u32;
            remaining = row.len() - visited;
            pieces -= 1;
        }
    }
    if pieces > 0 {
        widths = widths * 10 + remaining as u32 + 1;
    }
    (widths, visited as u32)
}

#[test]
fn repeated_leading_and_trailing_separators_and_scan_limits() {
    let pair = Pair::new("bands");
    for a in VALUES {
        for b in VALUES {
            let row = [a, 0, b];
            for sep in VALUES {
                pair.returns(
                    "widths",
                    (a, b, sep),
                    (fields(&row, 4, sep, false).0, fields(&row, 4, sep, true).0),
                );
            }
            for n in LIMITS {
                let (f, left) = fields(&row, n, 0, false);
                let (g, right) = fields(&row, n, 0, true);
                pair.returns("limit", (a, b, n), (f, g, left, right));
                let size = if b == 0 {
                    if a == 0 {
                        3u32
                    } else {
                        2
                    }
                } else {
                    1
                };
                pair.returns("tails", (a, b, n), (size, size.min(2), n.min(1), n.min(4)));
            }
        }
    }
}

#[test]
fn runs_are_in_index_order_and_short_circuit_at_the_first_match() {
    let pair = Pair::new("bands");
    for a in VALUES {
        for b in VALUES {
            for c in VALUES {
                let f = match (a <= b, b <= c) {
                    (true, true) => 3u32,
                    (true, false) => 21,
                    (false, true) => 12,
                    (false, false) => 111,
                };
                let (g, calls) = if a == b { (111u32, 1u32) } else { (12, 2) };
                pair.returns("grouped", (a, b, c), (f, g, calls));
            }
        }
    }
}

#[test]
fn mutable_groups_are_disjoint_and_have_the_right_separator_policy() {
    let pair = Pair::new("bands");
    for a in VALUES {
        for b in VALUES {
            let write = |x| if x == 0 { 2u32 } else { 1 };
            pair.returns("write", (a, b), (write(a), 2u32, write(b)));
            for n in LIMITS {
                let mut row = [a, 0, b];
                for p in row.splitn_mut(n as usize, |x| *x == 0) {
                    p.reverse();
                }
                for p in row.rsplitn_mut(n as usize, |x| *x == 1) {
                    p.reverse();
                }
                pair.returns("turn", (a, b, n), (row[0], row[1], row[2]));
            }
            for c in VALUES {
                let y = b ^ u32::from(a == b);
                let (x, z) = (a ^ 1, c ^ 1);
                pair.returns(
                    "mark",
                    (a, b, c),
                    (
                        x ^ 2,
                        y ^ (2 * u32::from(x != y)),
                        z ^ (2 * u32::from(y != z)),
                    ),
                );
            }
        }
    }
}
