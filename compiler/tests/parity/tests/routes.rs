//! Classify compact path headers. Five signals a missing boundary.
use super::Pair;

#[test]
fn routes_preserve_multibyte_offsets_and_empty_fields() {
    let p = Pair::new("routes");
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
        p.returns(
            "locate",
            (word,),
            (
                s.contains(".."),
                s.find('/').unwrap_or(5) as u32,
                s.rfind('/').unwrap_or(5) as u32,
            ),
        );
        p.returns("rooted", (word,), (s.starts_with('/'), s.ends_with('/')));
        p.returns(
            "strip",
            (word,),
            (
                s.strip_prefix("id").map(|t| t.len() as u32).unwrap_or(5),
                s.strip_suffix(".x").map(|t| t.len() as u32).unwrap_or(5),
            ),
        );
        p.returns(
            "parent",
            (word,),
            (
                s.split_once('/')
                    .map(|(first, _)| first.len() as u32)
                    .unwrap_or(5),
                s.rsplit_once('/')
                    .map(|(_, last)| last.len() as u32)
                    .unwrap_or(5),
            ),
        );
    }
}
