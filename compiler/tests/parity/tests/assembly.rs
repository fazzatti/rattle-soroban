use super::Pair;
use std::cmp::Reverse;

#[test]
fn stable_rankings_preserve_submission_order_and_visit_each_cached_key_once() {
    let p = Pair::new("assembly");
    for (a, b, c) in [
        (0u32, 0u32, 0u32),
        (3, 2, 1),
        (1, 2, 3),
        (9, 2, 16),
        (7, 4, 1),
        (13, 12, 18),
        (u32::MAX, 0, 1),
        (1, 0, u32::MAX),
    ] {
        let mut bids = [a, b, c];
        bids.sort_unstable();
        p.returns("rank", (a, b, c), (bids[0], bids[1], bids[2]));
        let mut jobs = [a, b, c];
        jobs.sort_by_key(|x| Reverse(*x % 7));
        p.returns("by_fee", (a, b, c), (jobs[0], jobs[1], jobs[2]));
        let mut tickets = [a, b, c];
        tickets.sort_by_key(|x| *x % 3);
        p.returns("tickets", (a, b, c), (tickets[0], tickets[1], tickets[2]));
        let mut line = [a, b, c];
        line.sort_by_key(|x| *x % 5);
        p.returns("cached", (a, b, c), (line[0], line[1], line[2], 3u32));
    }
}

#[test]
fn independent_frames_and_repeated_labels_keep_their_sources() {
    let p = Pair::new("assembly");
    for (a, b) in [(0u32, 1u32), (7, 7), (50, 90), (u32::MAX, 0)] {
        p.returns("packet", (a, b), (a, b, 4u32));
        for m in [0u32, 1, 2, 3, 4, 7, u32::MAX] {
            for entry in ["frame", "legacy"] {
                p.returns(entry, (a, b, m), (a, m, b));
            }
            let copies = m % 5 + 1;
            p.returns(
                "copies",
                (a, m),
                (a, if copies == 1 { 0u32 } else { a }, 2 * copies),
            );
        }
    }
}

#[test]
fn normalized_keys_only_fold_ascii_letters() {
    let p = Pair::new("assembly");
    for (lead, tail) in [
        (0u32, 255u32),
        (64, 65),
        (90, 91),
        (96, 97),
        (122, 123),
        (255, 128),
        (u32::MAX, 321),
    ] {
        let [a, b] = [lead as u8, tail as u8];
        p.returns(
            "lower",
            (lead, tail),
            (
                a.to_ascii_lowercase() as u32,
                b.to_ascii_lowercase() as u32,
                a as u32,
            ),
        );
        p.returns(
            "upper",
            (lead, tail),
            (
                a.to_ascii_uppercase() as u32,
                b.to_ascii_uppercase() as u32,
                b as u32,
            ),
        );
    }
}
