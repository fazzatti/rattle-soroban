//! Read the byte width of a delimited field. Five signals a missing field.
use super::Pair;

#[test]
#[allow(deprecated)] // Compare legacy and current APIs in the pinned release.
fn fields_preserve_multibyte_offsets_and_empty_fields() {
    let p = Pair::new("fields");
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
        for index in [0u32, 1, 2, 3, 4, u32::MAX] {
            let i = index as usize;
            p.returns(
                "components",
                (word, index),
                s.split('/')
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "pair",
                (word, index),
                s.splitn(2, '/')
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "chunks",
                (word, index),
                s.split_terminator('/')
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "separators",
                (word, index),
                s.split_inclusive('/')
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "markers",
                (word, index),
                s.matches("..")
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "positions",
                (word, index),
                s.match_indices("..")
                    .nth(i)
                    .map(|(idx, _)| idx as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "records",
                (word, index),
                s.lines().nth(i).map(|part| part.len() as u32).unwrap_or(5),
            );
            p.returns(
                "words",
                (word, index),
                s.split_whitespace()
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "ascii",
                (word, index),
                s.split_ascii_whitespace()
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "back_components",
                (word, index),
                s.rsplit('/')
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "back_pair",
                (word, index),
                s.rsplitn(2, '/')
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "back_chunks",
                (word, index),
                s.rsplit_terminator('/')
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "back_markers",
                (word, index),
                s.rmatches("..")
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "back_positions",
                (word, index),
                s.rmatch_indices("..")
                    .nth(i)
                    .map(|(idx, _)| idx as u32)
                    .unwrap_or(5),
            );
            p.returns(
                "legacy",
                (word, index),
                s.lines_any()
                    .nth(i)
                    .map(|part| part.len() as u32)
                    .unwrap_or(5),
            );
        }
    }
}
