//! Use Stellar's published Poseidon parameter sets for both sides.
use crate::Guest;
use soroban_poseidon::{Field, Poseidon2Config, Poseidon2Sponge, PoseidonConfig, PoseidonSponge};
use soroban_sdk::{crypto::bn254::Bn254Fr, vec, Vec, U256};

#[test]
fn the_guest_passes_the_poseidon_matrix_and_constants_in_sdk_order() {
    type Config = PoseidonSponge<3, Bn254Fr>;
    let g = Guest::new();
    let e = &g.env;
    let state = vec![
        e,
        U256::from_u32(e, 0),
        U256::from_u32(e, 7),
        U256::from_u32(e, 5),
    ];
    let matrix = Config::get_mds(e);
    let rounds = Config::get_rc(e);
    let expected = e.crypto_hazmat().poseidon_permutation(
        &state,
        Bn254Fr::symbol(),
        3,
        5,
        Config::ROUNDS_F,
        Config::ROUNDS_P,
        &matrix,
        &rounds,
    );
    let actual = g.call::<Vec<U256>>(
        "poseidon_permutation",
        (
            state,
            Bn254Fr::symbol(),
            3u32,
            5u32,
            Config::ROUNDS_F,
            Config::ROUNDS_P,
            matrix,
            rounds,
        ),
    );
    assert_eq!(actual, expected);
}

#[test]
fn the_guest_passes_the_poseidon2_diagonal_in_sdk_order() {
    type Config = Poseidon2Sponge<3, Bn254Fr>;
    let g = Guest::new();
    let e = &g.env;
    let state = vec![
        e,
        U256::from_u32(e, 42),
        U256::from_u32(e, 3),
        U256::from_u32(e, 0),
    ];
    let diagonal = Config::get_m_diag(e);
    let rounds = Config::get_rc(e);
    let expected = e.crypto_hazmat().poseidon2_permutation(
        &state,
        Bn254Fr::symbol(),
        3,
        5,
        Config::ROUNDS_F,
        Config::ROUNDS_P,
        &diagonal,
        &rounds,
    );
    let actual = g.call::<Vec<U256>>(
        "poseidon2_permutation",
        (
            state,
            Bn254Fr::symbol(),
            3u32,
            5u32,
            Config::ROUNDS_F,
            Config::ROUNDS_P,
            diagonal,
            rounds,
        ),
    );
    assert_eq!(actual, expected);
}
