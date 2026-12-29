use super::Pair;
use soroban_sdk::Bytes;

#[test]
fn generated_labels_and_mutable_references_preserve_order() {
    let p = Pair::new("batching");
    let bytes = |xs: &[u8]| Bytes::from_slice(p.env(), xs);
    for count in 0u32..=6 {
        if count > 5 {
            p.rejects("labels", (count,));
        } else {
            let mut labels = vec![7, 8];
            let mut serial = 10;
            labels.resize_with(count as usize, || {
                serial += 1;
                serial
            });
            labels.resize(3, 9);
            labels.extend_from_within(1..=2);
            p.returns("labels", (count,), bytes(&labels));
        }
    }
    for code in [0u32, 42, 254, 255, u32::MAX] {
        for at in 0u32..=4 {
            if at > 3 {
                p.rejects("amend", (at, code));
            } else {
                let mut jobs = vec![5, 8, (code as u8).wrapping_add(2)];
                jobs.insert(at as usize, 10);
                jobs.swap(0, 1);
                p.returns("amend", (at, code), bytes(&jobs));
            }
        }
        p.returns("rows", (code,), bytes(&[code as u8, 255, 1, 3]));
    }
}

#[test]
fn filtering_and_coalescing_are_stable_and_only_compare_neighbors() {
    let p = Pair::new("batching");
    for seed in [0u32, 1, 2, 3, 4, 10, 11, 20, 254, 255, 256, u32::MAX] {
        let mut jobs = vec![seed as u8, 2, 2, 3, (seed % 5) as u8];
        jobs.retain(|&n| n != 3);
        jobs.retain_mut(|n| {
            *n = n.wrapping_add(1);
            *n % 2 == 1
        });
        jobs.dedup();
        let removed = jobs.pop_if(|n| {
            *n = n.wrapping_add(1);
            *n > 4
        });
        p.returns(
            "compact",
            (seed,),
            (
                Bytes::from_slice(p.env(), &jobs),
                u32::from(removed.unwrap_or(0)),
            ),
        );
        for other in [0u32, 12, 21, 255] {
            let mut codes = vec![seed as u8, other as u8, 11, 12];
            codes.dedup_by_key(|n| *n / 10);
            codes.dedup_by(|next, previous| {
                let same = *next % 2 == *previous % 2;
                if same {
                    *previous = previous.wrapping_add(*next);
                }
                same
            });
            p.returns("runs", (seed, other), Bytes::from_slice(p.env(), &codes));
        }
    }
}

#[test]
fn edits_to_head_middle_and_tail_preserve_each_removed_sequence() {
    let p = Pair::new("batching");
    let bytes = |xs: &[u8]| Bytes::from_slice(p.env(), xs);
    for start in 0u32..=6 {
        for end in 0u32..=6 {
            if start > end || end > 5 {
                p.rejects("queue", (start, end));
                continue;
            }
            let mut jobs = vec![1u8, 2, 3, 4, 5];
            let replaced: Vec<_> = jobs.splice(start as usize..end as usize, [7, 8]).collect();
            let removed: Vec<_> = jobs.drain(..1).collect();
            let selected: Vec<_> = jobs
                .extract_if(.., |n| {
                    *n += 10;
                    *n % 2 == 0
                })
                .collect();
            p.returns(
                "queue",
                (start, end),
                (
                    bytes(&jobs),
                    bytes(&replaced),
                    bytes(&removed),
                    bytes(&selected),
                ),
            );
        }
    }
}
