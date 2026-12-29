//! Fixed-width labels use byte positions. Exercise every position,
//! including the ones that split a multibyte character.
use super::Pair;
const ROWS: [[u8; 4]; 15] = [
    *b"idaB",
    *b"ID  ",
    *b"\tA \n",
    *b"   \t",
    *b"'\n\0\\",
    *b"\x0bAzB",
    *b"a\xc3\xa9z",
    *b"a\xcc\x81x",
    *b"\xcc\x81xy",
    *b"\xe9\x9b\xaah",
    *b"\xf0\x9f\x9a\x80",
    *b"\xed\xa0\x80B",
    *b"a\xf0\x99\x80",
    *b"x\xe2\x82A",
    *b"\0\xc0\x80y",
];
#[test]
fn validate_and_scan_four_byte_labels() {
    let p = Pair::new("inscriptions");
    for data in ROWS {
        let word = u32::from_be_bytes(data);
        let parsed = core::str::from_utf8(&data);
        let validate = match parsed {
            Ok(s) => (true, s.len() as u32, 0, s.is_ascii()),
            Err(e) => (
                false,
                e.valid_up_to() as u32,
                e.error_len().unwrap_or(0) as u32,
                false,
            ),
        };
        p.returns("validate", (word,), validate);
        let s = parsed.unwrap_or("");
        p.returns(
            "margin",
            (word,),
            (
                s.trim_ascii().len() as u32,
                s.trim_ascii_start().len() as u32,
                s.trim_ascii_end().len() as u32,
            ),
        );
        for n in [0u32, 1, 2, 3, 4, 5, 12, 24, u32::MAX] {
            let i = n as usize;
            let args = (word, n);
            p.returns(
                "bounds",
                args,
                (
                    s.floor_char_boundary(i) as u32,
                    s.ceil_char_boundary(i) as u32,
                    s.is_char_boundary(i),
                    s.get(..i).is_some(),
                ),
            );
            let prefix = s.split_at_checked(i).map_or((257, false, false), |(a, b)| {
                (
                    b.as_bytes().first().map_or(256, |b| u32::from(*b)),
                    a.eq_ignore_ascii_case("id"),
                    b.is_empty(),
                )
            });
            p.returns("prefix", args, prefix);
            p.returns(
                "positions",
                args,
                (
                    s.chars().nth(i).unwrap_or('?') as u32,
                    s.char_indices()
                        .rev()
                        .nth(i)
                        .map_or(4, |(idx, _)| idx as u32),
                ),
            );
            p.returns(
                "units",
                args,
                (
                    s.bytes().rev().nth(i).map_or(256, u32::from),
                    s.encode_utf16().nth(i).map_or(65536, u32::from),
                ),
            );
            for (style, ch) in [
                (0u32, s.escape_debug().nth(i)),
                (1, s.escape_default().nth(i)),
                (2, s.escape_unicode().nth(i)),
            ] {
                p.returns("quoted", (word, n, style), ch.unwrap_or('?') as u32);
            }
        }
    }
}
#[test]
fn invalid_utf8_and_partial_characters_never_accept_an_edit() {
    let p = Pair::new("inscriptions");
    for data in ROWS {
        for n in [0u32, 1, 2, 3, 4, 5, u32::MAX] {
            let args = (u32::from_be_bytes(data), n);
            let i = n as usize;
            if !core::str::from_utf8(&data).is_ok_and(|s| s.is_char_boundary(i)) {
                p.rejects("edit", args);
                p.rejects("overwrite", args);
                continue;
            }
            let mut edited = data;
            edited[..i].make_ascii_uppercase();
            edited[i..].make_ascii_lowercase();
            p.returns("edit", args, u32::from_be_bytes(edited));
            let mut overwritten = data;
            let (a, b) = core::str::from_utf8_mut(&mut overwritten)
                .unwrap()
                .split_at_mut(i);
            if let Some(v) = a.get_mut(..2) {
                v.make_ascii_lowercase();
            }
            b.make_ascii_uppercase();
            p.returns("overwrite", args, u32::from_be_bytes(overwritten));
        }
    }
}
