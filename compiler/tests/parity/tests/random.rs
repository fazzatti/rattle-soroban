use super::Pair;
use soroban_sdk::{vec, Bytes, BytesN, TryFromVal, Val, Vec};

#[test]
fn identical_seeds_consume_the_same_number_of_random_words() {
    let p = Pair::new("random");
    let seed = BytesN::from_array(p.env(), &[5; 32]);
    let first = p.compare("stream", (seed.clone(), 7u32)).unwrap();
    assert_eq!(p.compare("stream", (seed, 7u32)).unwrap(), first);
    assert_ne!(
        p.compare("stream", (BytesN::from_array(p.env(), &[6; 32]), 7u32))
            .unwrap(),
        first
    );
    let (_, bytes, fixed, seq) = <(u64, Bytes, BytesN<8>, u32)>::try_from_val(
        p.env(),
        &Val::try_from_val(p.env(), &first).unwrap(),
    )
    .unwrap();
    assert_eq!(bytes.len(), 7);
    assert_eq!(fixed.len(), 8);
    assert_eq!(seq, 100);
}

#[test]
fn an_inclusive_singleton_range_returns_the_upper_endpoint() {
    let p = Pair::new("random");
    p.returns("range", (u64::MAX, u64::MAX), u64::MAX);
}

#[test]
fn inverted_ranges_are_rejected_by_the_host() {
    let p = Pair::new("random");
    p.rejects("range", (2u64, 1u64));
}

#[test]
fn excluded_upper_bound_becomes_the_last_included_value() {
    let p = Pair::new("random");
    p.returns("half_open", (1u64,), 0u64);
}

#[test]
fn empty_half_open_range_cannot_wrap_around_to_maximum() {
    let p = Pair::new("random");
    p.rejects("half_open", (0u64,));
}

#[test]
fn unbounded_tail_includes_the_maximum() {
    let p = Pair::new("random");
    p.returns("tail", (u64::MAX,), u64::MAX);
}

#[test]
fn filling_replaces_bytes_and_preserves_their_lengths() {
    let p = Pair::new("random");
    let input = Bytes::from_slice(p.env(), &[0; 21]);
    let fixed = BytesN::from_array(p.env(), &[0; 8]);
    let out = p
        .compare("replace", (input.clone(), fixed.clone()))
        .unwrap();
    let (a, b, n) = <(Bytes, BytesN<8>, u64)>::try_from_val(
        p.env(),
        &Val::try_from_val(p.env(), &out).unwrap(),
    )
    .unwrap();
    assert_eq!(a.len(), input.len());
    assert_ne!(a, input);
    assert_ne!(b, fixed);
    assert_ne!(n, 0);
}

#[test]
fn shuffling_copies_keeps_the_original_and_the_full_multiset() {
    let p = Pair::new("random");
    let original = vec![p.env(), 5u32, 2, 2, 3, 1, 4, 5];
    let out = p.compare("permute", (original.clone(),)).unwrap();
    let (a, b, c, unchanged) = <(Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>)>::try_from_val(
        p.env(),
        &Val::try_from_val(p.env(), &out).unwrap(),
    )
    .unwrap();
    assert_eq!(unchanged, original);
    for permutation in [a, b, c] {
        let mut sorted = permutation.iter().collect::<std::vec::Vec<_>>();
        sorted.sort_unstable();
        assert_eq!(sorted, [1, 2, 2, 3, 4, 5, 5]);
    }
}

#[test]
fn shuffling_an_empty_vector_keeps_it_empty() {
    let p = Pair::new("random");
    let v = Vec::<u32>::new(p.env());
    p.returns(
        "permute",
        (v.clone(),),
        (v.clone(), v.clone(), v.clone(), v),
    );
}

#[test]
fn fixed_draws_match_the_selected_slice_and_leave_the_same_next_word() {
    let p = Pair::new("random");
    let e = p.env();
    let seed = BytesN::from_array(e, &[27; 32]);
    let draws = p.compare("batches", (seed.clone(),)).unwrap();
    let (first, second, _) =
        <(BytesN<6>, BytesN<4>, u64)>::try_from_val(e, &Val::try_from_val(e, &draws).unwrap())
            .unwrap();
    assert_ne!(second.to_array(), [0; 4]);
    let window = |start: u32, end: u32| {
        let out = p.compare("window", (seed.clone(), start, end)).unwrap();
        let (bytes, next) =
            <(BytesN<8>, u64)>::try_from_val(e, &Val::try_from_val(e, &out).unwrap()).unwrap();
        (bytes.to_array(), next)
    };
    let (left, next) = window(0, 6);
    assert_eq!(&left[..6], &first.to_array());
    assert_eq!(&left[6..], &[165; 2]);
    for start in [1, 2] {
        let mut expected = [165; 8];
        expected[start..start + 6].copy_from_slice(&first.to_array());
        assert_eq!(window(start as u32, start as u32 + 6), (expected, next));
    }
    let empty = window(0, 0);
    assert_eq!(empty.0, [165; 8]);
    assert_eq!(window(8, 8), empty);
    assert_eq!(window(3, 3), empty);
    assert_ne!(window(0, 8).0, empty.0);
    p.rejects("window", (seed.clone(), 5u32, 3u32));
    p.rejects("window", (seed.clone(), 0u32, 9u32));
    p.rejects("window", (seed, u32::MAX, u32::MAX));
}

#[test]
fn typed_handles_preserve_open_bounds_and_the_persistent_draw() {
    let p = Pair::new("random");
    p.returns("ticket", (1u32, 5u64, 7u64), (6u64, 100u32));
    p.returns(
        "ticket",
        (1u32, u64::MAX - 2, u64::MAX),
        (u64::MAX - 1, 100u32),
    );
    let out = p.compare("ticket", (2u32, 1u64, 99u64)).unwrap();
    let (draw, seq) =
        <(u64, u32)>::try_from_val(p.env(), &Val::try_from_val(p.env(), &out).unwrap()).unwrap();
    assert!((2..99).contains(&draw));
    assert_eq!(seq, 100);
    for (lo, hi) in [(4, 5), (11, 9), (u64::MAX, u64::MAX), (0, 0)] {
        p.rejects("ticket", (1u32, lo, hi));
    }
}
