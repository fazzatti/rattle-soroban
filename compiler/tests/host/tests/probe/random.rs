use crate::Guest;
use soroban_sdk::{vec, Bytes, BytesN, Vec};

#[test]
fn random_draws_have_the_requested_domain() {
    let g = Guest::new();
    g.call::<()>("prng_reseed", (BytesN::from_array(&g.env, &[17; 32]),));
    assert_eq!(g.call::<Bytes>("prng_bytes_new", (32u32,)).len(), 32);
    assert_eq!(
        g.call::<u64>("prng_u64_in_inclusive_range", (u64::MAX, u64::MAX)),
        u64::MAX
    );
}

#[test]
fn a_shuffle_is_a_permutation() {
    let g = Guest::new();
    let original = vec![&g.env, 4u32, 6u32, 9u32];
    let shuffled = g.call::<Vec<u32>>("prng_vec_shuffle", (&original,));
    let mut values = shuffled.iter().collect::<std::vec::Vec<_>>();
    values.sort_unstable();
    assert_eq!(values, [4, 6, 9]);
}
