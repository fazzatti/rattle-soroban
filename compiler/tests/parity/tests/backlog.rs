use super::Pair;
use soroban_sdk::Vec;

#[test]
fn pending_items_follow_the_same_edit_and_removal_order() {
    let pair = Pair::new("backlog");
    for n in 0u32..=5 {
        if n > 4 {
            pair.rejects("count", (n,));
        } else {
            pair.returns("count", (n,), n);
        }
        let jobs: std::vec::Vec<_> = [1u32, u32::MAX, 7, 0, 5][..n as usize].to_vec();
        let xs = Vec::from_slice(pair.env(), &jobs);
        for index in 0..=n + 1 {
            let args = (&xs, index, 42u32);
            if n > 4 || index > n {
                pair.rejects("undo", args);
                continue;
            }
            let mut work = jobs.clone();
            work.insert(index as usize, 42u32);
            let first = work.swap_remove(0);
            let last = work.pop();
            let rest = work
                .into_iter()
                .fold(0u32, |s, x| s.wrapping_mul(7).wrapping_add(x));
            pair.returns("undo", args, (first, last, rest));
        }
    }
}

#[test]
fn byte_views_and_split_off_preserve_independent_snapshots() {
    let pair = Pair::new("backlog");
    for n in [0u32, 1, 2, 3, 4, 254, 255, 256, u32::MAX] {
        let (a, b, c) = (7u32, u32::MAX, 1u32);
        if n > 3 {
            pair.rejects("split", (a, b, c, n));
        } else {
            let rest = [a, b, c];
            let all = [a, b].into_iter().chain(rest[n as usize..].iter().copied());
            let total = all.fold(0u32, |s, x| s.wrapping_mul(5).wrapping_add(x));
            pair.returns("split", (a, b, c, n), (total, 0u32, 5 - n));
        }
        pair.returns(
            "bytes",
            (n,),
            (0u32, u32::from((n as u8).wrapping_add(1)), 5u32),
        );
    }
}

#[test]
fn allocated_copy_has_an_independent_length_and_contents() {
    use soroban_sdk::Bytes;
    let p = Pair::new("backlog");
    for n in [0usize, 1, 7, 32, 257, 1024] {
        let mut data: std::vec::Vec<u8> = (0..n).map(|i| (i ^ 0x41) as u8).collect();
        let original = Bytes::from_slice(p.env(), &data);
        if let Some(x) = data.first_mut() {
            *x ^= 255;
        }
        data.push(0x23);
        let edited = Bytes::from_slice(p.env(), &data);
        p.returns("snapshot", (&original, 0x123u32), (&original, edited));
    }
}
