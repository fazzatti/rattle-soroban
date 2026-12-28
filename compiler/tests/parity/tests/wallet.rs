use super::Pair;
use soroban_sdk::{Bytes, Error, U256};

// An independent base-256 calculation. Arithmetic right shift retains
// the borrow when a signed column falls below zero.
fn combine(left: &[u8], right: &[u8], sign: i16) -> [u8; 32] {
    let mut out = [0u8; 32];
    let mut carry = 0;
    for i in (0..32).rev() {
        let column = i16::from(left[i]) + sign * i16::from(right[i]) + carry;
        out[i] = column as u8;
        carry = column >> 8;
    }
    out
}

#[test]
fn preview_reorders_accounts_and_handles_borrow_carry_and_trailing_bytes() {
    let p = Pair::new("wallet");
    for len in [160, 161, 191, 192] {
        let mut fields = [0u8; 192];
        for (i, b) in fields.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(17).wrapping_add(3);
        }
        if len == 160 {
            fields[32..64].fill(0);
            fields[96..128].fill(255);
            fields[128..159].fill(0);
            fields[159] = 1;
        } else if len == 191 {
            fields[32..64].fill(0);
            fields[63] = 9;
            fields[96..160].fill(0);
            fields[127] = 3;
            fields[159] = 4;
        } else if len == 161 {
            fields[32..64].fill(0);
            fields[43] = 1;
            fields[96..128].fill(255);
            fields[106] = 0;
            fields[128..160].fill(0);
            fields[149] = 1;
        }
        let amount = &fields[128..160];
        let mut response = [0u8; 128];
        response[..32].copy_from_slice(&fields[64..96]);
        response[32..64].copy_from_slice(&combine(&fields[96..128], amount, 1));
        response[64..96].copy_from_slice(&fields[..32]);
        response[96..].copy_from_slice(&combine(&fields[32..64], amount, -1));
        p.returns(
            "preview",
            (Bytes::from_slice(p.env(), &fields[..len]),),
            Bytes::from_array(p.env(), &response),
        );
    }
}

#[test]
fn incomplete_and_oversized_packets_have_distinct_errors() {
    let p = Pair::new("wallet");
    for (len, code) in [(0, 1), (31, 1), (128, 1), (159, 1), (193, 2), (256, 2)] {
        let input = Bytes::from_slice(p.env(), &[0xffu8; 256][..len]);
        assert_eq!(
            p.compare("preview", (input,)),
            Err(Error::from_contract_error(code))
        );
    }
}

#[test]
fn single_words_match_signed_column_arithmetic_over_all_four_limbs() {
    let p = Pair::new("wallet");
    let word = |data| U256::from_be_bytes(p.env(), &Bytes::from_array(p.env(), &data));
    let mut unit = [0u8; 32];
    unit[31] = 1;
    let mut middle = [0u8; 32];
    middle[15] = 1;
    for (x, y) in [
        ([0; 32], unit),
        ([255; 32], unit),
        ([255; 32], [255; 32]),
        (middle, unit),
        (unit, middle),
        ([0x47; 32], [0x29; 32]),
    ] {
        let sum = combine(&x, &y, 1);
        let diff = combine(&x, &y, -1);
        p.returns("arithmetic", (word(x), word(y)), (word(sum), word(diff)));
    }
}
