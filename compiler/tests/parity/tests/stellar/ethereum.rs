//! The upstream eth_abi example uses a 128-byte staging buffer for a
//! three-word ABI input. Compute the expected sum independently by bytes.
use super::Pair;
use soroban_sdk::{Bytes, Error};

#[test]
fn the_identifier_survives_and_the_sum_wraps_at_256_bits() {
    let p = Pair::new("eth_abi");
    let e = p.env();
    let one = {
        let mut word = [0u8; 32];
        word[31] = 1;
        word
    };
    let half = {
        let mut word = [0u8; 32];
        word[0] = 0x80;
        word
    };
    let middle = {
        let mut word = [0u8; 32];
        word[13..].fill(255);
        word
    };
    let two = {
        let mut word = [0u8; 32];
        word[31] = 2;
        word
    };
    for (b, c) in [
        (one, two),
        (middle, one),
        ([0u8; 32], [0; 32]),
        (one, one),
        ([255; 32], one),
        (half, half),
        ([255; 32], [255; 32]),
        (core::array::from_fn(|i| (255 - i) as u8), [123; 32]),
    ] {
        let id = core::array::from_fn::<_, 32, _>(|i| (i * 7 + 3) as u8);
        let mut packed = [0xde; 128];
        packed[..32].copy_from_slice(&id);
        packed[32..64].copy_from_slice(&b);
        packed[64..96].copy_from_slice(&c);
        let mut output = [0u8; 64];
        output[..32].copy_from_slice(&id);
        let mut carry = 0u16;
        for i in (0..32).rev() {
            let value = u16::from(b[i]) + u16::from(c[i]) + carry;
            output[32 + i] = value as u8;
            carry = value >> 8;
        }
        for n in [96, 97, 112, 127, 128] {
            let data = Bytes::from_slice(e, &packed[..n]);
            p.returns("exec", (&data,), Bytes::from_slice(e, &output));
        }
    }
}

#[test]
fn a_short_word_is_a_decode_error_and_an_oversized_input_is_a_bounds_trap() {
    let p = Pair::new("eth_abi");
    for n in [0, 1, 31, 32, 63, 64, 65, 95] {
        let data = Bytes::from_slice(p.env(), &[0xa5; 96][..n]);
        assert_eq!(
            p.compare("exec", (&data,)),
            Err(Error::from_contract_error(1))
        );
    }
    for n in [129, 160, 256] {
        let data = Bytes::from_slice(p.env(), &[0x41; 256][..n]);
        p.rejects("exec", (&data,));
    }
}
