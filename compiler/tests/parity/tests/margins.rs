//! Normalize padded UTF-8 labels before recording their byte length.
use super::Pair;

#[test]
#[allow(deprecated)] // Compare legacy and current APIs in the pinned release.
fn margins_preserve_multibyte_offsets_and_empty_fields() {
    let p = Pair::new("margins");
    for data in [
        *b"id.x",
        *b"idid",
        *b".x.x",
        *b"/a//",
        *b"a/bc",
        *b"/ab/",
        *b"////",
        *b"...!",
        *b"....",
        *b"A\r\nB",
        *b"\n\nb\r",
        *b"\r\n\r\n",
        *b"\x0b a ",
        *b"  \t\n",
        *b"a\xc3\xa9/",
        *b"\xc2\xa0ab",
        *b"X\xe2\x80\x83",
        *b"\xf0\x9f\x9a\x80",
        *b"\xff\xff\xff\xff",
    ] {
        let word = u32::from_be_bytes(data);
        let s = str::from_utf8(&data).unwrap_or("");
        p.returns("padding", (word,), s.trim().len() as u32);
        p.returns("leading", (word,), s.trim_start().len() as u32);
        p.returns("trailing", (word,), s.trim_end().len() as u32);
        p.returns("both", (word,), s.trim_matches('/').len() as u32);
        p.returns("prefix", (word,), s.trim_start_matches("id").len() as u32);
        p.returns("suffix", (word,), s.trim_end_matches(".x").len() as u32);
        p.returns("left", (word,), s.trim_left().len() as u32);
        p.returns("right", (word,), s.trim_right().len() as u32);
        p.returns("open", (word,), s.trim_left_matches('/').len() as u32);
        p.returns("close", (word,), s.trim_right_matches('/').len() as u32);
    }
}
