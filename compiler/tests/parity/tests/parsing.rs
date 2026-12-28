use super::Pair;
use soroban_sdk::BytesN;
use std::num::{IntErrorKind, NonZeroI8};

#[test]
fn one_byte_digit_excludes_other_scalars_and_invalid_utf8() {
    let p = Pair::new("parsing");
    for n in [
        0u32,
        32,
        43,
        45,
        47,
        48,
        49,
        57,
        58,
        127,
        128,
        192,
        240,
        255,
        304,
        u32::MAX,
    ] {
        let b = n as u8;
        let expected = b.is_ascii_digit().then(|| u32::from(b - b'0'));
        p.returns("digit", (n,), expected);
    }
}

#[test]
fn signed_adjustments_preserve_the_first_failing_digit() {
    let p = Pair::new("parsing");
    for field in [
        *b"-128",
        *b"-129",
        *b"+127",
        *b"+128",
        *b"1270",
        *b"128x",
        *b"99x0",
        *b"-000",
        *b"+000",
        *b"-007",
        *b"0001",
        *b" 123",
        *b"1_00",
        *b"+-22",
        *b"12 3",
        *b"\xc3\xa901",
        *b"123\xff",
        *b"123\xe2",
    ] {
        for n in [0u32, 1, 2, 3, 4, 5] {
            let expected = match std::str::from_utf8(&field) {
                Err(_) => (0i32, 6u32),
                Ok(s) => match s.get(..n as usize) {
                    None => (0, 7),
                    Some(raw) => match raw.parse::<NonZeroI8>() {
                        Ok(v) => (i32::from(v.get()), 0),
                        Err(err) => (
                            0,
                            match err.kind() {
                                IntErrorKind::Empty => 1,
                                IntErrorKind::InvalidDigit => 2,
                                IntErrorKind::PosOverflow => 3,
                                IntErrorKind::NegOverflow => 4,
                                IntErrorKind::Zero => 5,
                                _ => 8,
                            },
                        ),
                    },
                },
            };
            p.returns("adjustment", (u32::from_be_bytes(field), n), expected);
        }
    }
}

#[test]
fn switches_and_labels_require_exactly_one_value() {
    let p = Pair::new("parsing");
    for field in [
        *b"true ",
        *b"false",
        *b"True!",
        *b"TRUE ",
        *b"FALSE",
        *b"0\0\0\0\0",
        *b"true\xff",
    ] {
        let guest = BytesN::from_array(p.env(), &field);
        for n in [0u32, 1, 4, 5, 6] {
            let expected = std::str::from_utf8(&field)
                .ok()
                .and_then(|s| s.get(..n as usize))
                .and_then(|s| s.parse::<bool>().ok());
            p.returns("enabled", (guest.clone(), n), expected);
        }
    }
    for word in [
        *b"Z   ",
        *b"\xc3\xa9xy",
        *b"\xe2\x82\xac.",
        *b"\xf0\x9f\x9a\x80",
        *b"\0abc",
        *b"\xc0\x80ab",
        *b"a\xed\xa0\x80",
        *b"a\xf0\x9f\x9a",
    ] {
        for n in [0u32, 1, 2, 3, 4, u32::MAX] {
            let expected = std::str::from_utf8(&word)
                .ok()
                .and_then(|s| s.get(..n as usize))
                .and_then(|s| s.parse::<char>().ok())
                .map(u32::from);
            p.returns("label", (u32::from_be_bytes(word), n), expected);
        }
    }
}

#[test]
fn signed_radix_preserves_the_first_failure_and_rejects_bad_bases() {
    let p = Pair::new("parsing");
    for (bytes, len, base) in [
        (*b"    ", 0u32, 0u32),
        (*b"1   ", 1, 1),
        (*b"1   ", 1, 37),
        (*b"z   ", 1, u32::MAX),
        (*b"    ", 0, 16),
        (*b"10  ", 5, 16),
        (*b"\xc3\xa9xy", 1, 36),
        (*b"1\xff  ", 1, 10),
        (*b"0101", 4, 2),
        (*b"0112", 4, 2),
        (*b"-101", 4, 2),
        (*b"+77 ", 3, 8),
        (*b"+7F ", 3, 16),
        (*b"80  ", 2, 16),
        (*b"-80 ", 3, 16),
        (*b"-81 ", 3, 16),
        (*b"7f  ", 2, 16),
        (*b"0x7f", 4, 16),
        (*b"3G  ", 2, 16),
        (*b"80? ", 3, 16),
        (*b"7f? ", 3, 16),
        (*b"3j  ", 2, 36),
        (*b"3k  ", 2, 36),
        (*b"Z   ", 1, 36),
        (*b"z   ", 1, 35),
    ] {
        let expected = if !(2..=36).contains(&base) {
            (0i32, 9u32)
        } else {
            match std::str::from_utf8(&bytes) {
                Err(_) => (0, 6),
                Ok(s) => match s.get(..len as usize) {
                    None => (0, 7),
                    Some(raw) => match i8::from_str_radix(raw, base) {
                        Ok(v) => (i32::from(v), 0),
                        Err(err) => (
                            0,
                            match err.kind() {
                                IntErrorKind::Empty => 1,
                                IntErrorKind::InvalidDigit => 2,
                                IntErrorKind::PosOverflow => 3,
                                IntErrorKind::NegOverflow => 4,
                                _ => 8,
                            },
                        ),
                    },
                },
            }
        };
        p.returns("radix", (u32::from_be_bytes(bytes), len, base), expected);
    }
}
