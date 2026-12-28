//! Use the pinned host's independent Rust implementations for scalar
//! properties. Error handling and padding are part of the contract.
use super::Pair;
const SCALARS: &[char] = &[
    '\0',
    '\t',
    '\u{b}',
    '\n',
    '"',
    '\'',
    '\\',
    ' ',
    '0',
    '9',
    'A',
    'f',
    'z',
    '~',
    '\u{7f}',
    'é',
    'ß',
    'İ',
    'π',
    '\u{301}',
    '\u{2003}',
    'Ⅷ',
    'ﬃ',
    '雪',
    '\u{d7ff}',
    '\u{e000}',
    '\u{ffff}',
    '𐀀',
    '🛰',
    char::MAX,
];

fn mask(flags: &[bool]) -> u32 {
    flags
        .iter()
        .enumerate()
        .fold(0, |v, (i, b)| v | ((*b as u32) << i))
}

#[test]
fn categories_and_ascii_have_distinct_meanings() {
    let pair = Pair::new("alphabet");
    for &c in SCALARS {
        let n = c as u32;
        let properties = mask(&[
            c.is_alphabetic(),
            c.is_numeric(),
            c.is_uppercase(),
            c.is_lowercase(),
            c.is_whitespace(),
            c.is_control(),
            c.is_alphanumeric(),
        ]);
        pair.returns("properties", (n,), properties);
        let flags = mask(&[
            c.is_ascii(),
            c.is_ascii_alphabetic(),
            c.is_ascii_alphanumeric(),
            c.is_ascii_control(),
            c.is_ascii_digit(),
            c.is_ascii_graphic(),
            c.is_ascii_hexdigit(),
            c.is_ascii_lowercase(),
            c.is_ascii_punctuation(),
            c.is_ascii_uppercase(),
            c.is_ascii_whitespace(),
        ]);
        pair.returns(
            "ascii",
            (n,),
            (
                flags,
                c.to_ascii_uppercase() as u32,
                c.to_ascii_lowercase() as u32,
                true,
            ),
        );
    }
    for bad in [0xd800u32, 0xdfff, 0x110000, u32::MAX] {
        pair.returns("properties", (bad,), 0u32);
    }
}

#[test]
fn full_case_expansion_and_escape_positions() {
    let pair = Pair::new("alphabet");
    for &c in SCALARS {
        let n = c as u32;
        for i in 0..=3usize {
            let upper = c.to_uppercase().nth(i).unwrap_or('?');
            let lower = c.to_lowercase().nth(i).unwrap_or('?');
            pair.returns("cases", (n, i as u32), (upper as u32, lower as u32));
        }
        for i in 0..=c.escape_unicode().count() {
            let plain = c.escape_default().nth(i).unwrap_or('?');
            let debug = c.escape_debug().nth(i).unwrap_or('?');
            let unicode = c.escape_unicode().nth(i).unwrap_or('?');
            pair.returns(
                "notation",
                (n, i as u32),
                (plain as u32, debug as u32, unicode as u32),
            );
        }
    }
}

#[test]
fn encoded_units_preserve_padding_and_surrogates() {
    let pair = Pair::new("alphabet");
    for &c in SCALARS {
        let mut bytes = [42; 4];
        let mut units = [0; 2];
        let n = c.encode_utf8(&mut bytes).len() as u32;
        let m = c.encode_utf16(&mut units).len() as u32;
        let packed = (u32::from(units[0]) << 16) | u32::from(units[1]);
        pair.returns(
            "units",
            (c as u32,),
            (u32::from_be_bytes(bytes), packed, n, m),
        );
    }
    for bad in [0xd800u32, 0xdfff, 0x110000, u32::MAX] {
        pair.rejects("units", (bad,));
    }
    for (a, b, x, expected) in [
        (
            0xd83du32,
            0xde80u32,
            0x41u32,
            ('🚀' as u32, 65u32, 0x110000u32),
        ),
        (65, 0xd800, 0xdc00, (65, 0x10000, 0x110000)),
        (0xd800, 0xd83d, 0xde80, (0x1d800, 0x1f680, 0x110000)),
        (0xdc00, 65, 0xd800, (0x1dc00, 65, 0xfffd)),
        (65, 0xdc00, 0x42, (65, 0xfffd, 66)),
        (0xdbff, 0xdfff, u32::MAX, (0x10ffff, 0xffff, 0x110000)),
    ] {
        pair.returns("stream", (a, b, x), expected);
    }
}

#[test]
fn radix_conversion_has_a_checked_domain() {
    let pair = Pair::new("alphabet");
    for base in [2u32, 8, 10, 16, 36] {
        for c in ['0', '1', '2', '8', 'a', 'Z', 'F', 'g', '０', '🛰'] {
            let digit = c.to_digit(base);
            let normalized = digit.and_then(|v| char::from_digit(v, base)).unwrap_or('?');
            pair.returns(
                "digits",
                (c as u32, base),
                (digit.unwrap_or(36), digit.is_some(), normalized as u32),
            );
        }
    }
    for base in [0u32, 1, 37, u32::MAX] {
        pair.rejects("digits", (64u32, base));
    }
}
