//! Check the order of probes, which duplicate is selected and each
//! original position after the three independent borrows have expired.
use super::Pair;

const VALUES: [u32; 4] = [0, 1, 5, u32::MAX];
const LIMITS: [u32; 6] = [0, 1, 2, 3, 4, u32::MAX];

#[test]
fn extreme_and_interior_ranks_preserve_callback_order() {
    let p = Pair::new("pivots");
    for a in VALUES {
        for b in VALUES {
            for c in VALUES {
                for k in 0..=3u32 {
                    let mut row = [a, b, c, a];
                    let rank = k as usize;
                    if k == 0 || k == 3 {
                        let best = if k == 0 {
                            a.min(b).min(c)
                        } else {
                            a.max(b).max(c)
                        };
                        row.swap(rank, [a, b, c, a].iter().position(|&x| x == best).unwrap());
                    } else {
                        row.sort_unstable();
                    }
                    let value = row[rank];
                    row[..rank].reverse();
                    row[rank] ^= 8;
                    row[rank + 1..].reverse();
                    p.returns(
                        "pivot",
                        (a, b, c, k),
                        (row[0], row[1], row[2], row[3], value, 9 * k + 3),
                    );
                    if k < 3 {
                        let mut row = [a, b, c];
                        let mut trace = 0u32;
                        let (_, v, _) = row.select_nth_unstable_by_key(rank, |x| {
                            trace = trace * 3 + *x % 3;
                            *x % 3
                        });
                        *v ^= 1;
                        p.returns("buckets", (a, b, c, k), (row[0], row[1], row[2], trace));
                    }
                }
                for n in 1..=3u32 {
                    for k in 0..n {
                        let mut row = [a, b, c];
                        let mut calls = 0u32;
                        let (_, v, _) =
                            row[..n as usize].select_nth_unstable_by(k as usize, |x, y| {
                                calls += 1;
                                y.cmp(x)
                            });
                        let chosen = *v;
                        p.returns(
                            "flip",
                            (a, b, c, k, n),
                            (row[0], row[1], row[2], chosen, calls),
                        );
                    }
                }
            }
        }
    }
    for k in [4u32, u32::MAX] {
        p.rejects("pivot", (4u32, 0u32, 1u32, k));
        p.rejects("buckets", (4u32, 0u32, 1u32, k));
    }
    for (k, n) in [(0u32, 0u32), (3, 3), (1, 4), (u32::MAX, 1)] {
        p.rejects("flip", (4u32, 0u32, 1u32, k, n));
    }
}

#[test]
fn errors_precede_projection_and_first_error_wins() {
    let p = Pair::new("pivots");
    for i in LIMITS {
        for j in LIMITS {
            for k in LIMITS {
                let mut row = [3u32, 5, 7];
                let mut code = 0u32;
                let mut used = [false; 3];
                for (index, amount) in [(i, 1), (j, 2), (k, 4)] {
                    if index >= 3 {
                        code = 1;
                        break;
                    }
                    if used[index as usize] {
                        code = 2;
                        break;
                    }
                    used[index as usize] = true;
                    row[index as usize] += amount;
                }
                if code != 0 {
                    row = [3, 5, 7];
                }
                p.returns("assign", (i, j, k), (row[0], row[1], row[2], code));
            }
        }
    }
}

#[test]
fn adjacent_windows_empty_ranges_and_closed_ends() {
    let p = Pair::new("pivots");
    let spans = [
        (0u32, 0u32),
        (0, 1),
        (0, 2),
        (0, 3),
        (0, 4),
        (1, 1),
        (1, 2),
        (2, 1),
        (2, 2),
        (2, 3),
        (2, 4),
        (3, 4),
        (3, 3),
        (4, 4),
        (3, 5),
        (0, u32::MAX),
        (u32::MAX, u32::MAX),
    ];
    for (a, b) in spans {
        for (c, d) in spans {
            let mut row = [1u32, 2, 3, 4];
            let code = if a > b || c > d || b > 4 || d > 4 {
                1u32
            } else if a < d && c < b {
                2
            } else {
                row[a as usize..b as usize].reverse();
                row[c as usize..d as usize].fill(9);
                0
            };
            p.returns("edge", (a, b, c, d), (row[0], row[1], row[2], row[3], code));
            let mut row = [5u32, 6, 7];
            let ok = a <= b && c <= d && b < 3 && d < 3 && (b < c || d < a);
            if ok {
                row[a as usize..=b as usize].fill(8);
                row[c as usize..=d as usize].fill(9);
            }
            p.returns(
                "closed",
                (a, b, c, d),
                (row[0], row[1], row[2], u32::from(!ok)),
            );
        }
    }
}
