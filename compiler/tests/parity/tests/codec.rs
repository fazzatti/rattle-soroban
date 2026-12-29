use super::Pair;

#[test]
fn escaped_positions_work_from_either_end() {
    let p = Pair::new("codec");
    for a in [0u8, 9, 10, 13, 32, b'"', b'\'', b'\\', b'0', b'~', 127, 255] {
        for b in [0u8, b'x', b'\\'] {
            let bytes = [a, b].escape_ascii().collect::<Vec<_>>();
            for n in (0..=bytes.len() as u32).chain([u32::MAX]) {
                let i = n as usize;
                let at = bytes.get(i).map_or(256, |&v| v as u32);
                let back = bytes.iter().rev().nth(i).map_or(256, |&v| v as u32);
                p.returns(
                    "escaped",
                    (a as u32, b as u32, n),
                    (bytes.len() as u32, at, back),
                );
            }
        }
    }
}

#[test]
fn continuation_bounds_preserve_the_first_byte_of_the_next_chunk() {
    let p = Pair::new("codec");
    // Include both sides of each UTF-8 lead or continuation restriction,
    // incomplete final sequences and a valid prefix followed by an error.
    for word in [
        0u32, 0x61425a7f, 0x61806280, 0x6180c380, 0xbfbfbfbf, 0xc0800000, 0xc1bf4180, 0xc27f0000,
        0xc2800061, 0xdfbf7f62, 0xe09f8000, 0xe0a08000, 0xe1bf8000, 0xed9fbf00, 0xeda08000,
        0xef80807f, 0xf08f8080, 0xf0908080, 0xf18080bf, 0xf48fbfbf, 0xf4908080, 0xf5808080,
        0xfeedabcd, 0xffffffff, 0x61c2c380, 0x61e1827f, 0x61f08080, 0xf09f92a9, 0xf09f92c0,
    ] {
        let bytes = word.to_be_bytes();
        for n in 0..=4u32 {
            let expected =
                bytes[..n as usize]
                    .utf8_chunks()
                    .next()
                    .map_or((0u32, 0u32, 0u32), |x| {
                        (
                            x.valid().len() as u32,
                            x.invalid().len() as u32,
                            x.invalid().first().copied().unwrap_or(0) as u32,
                        )
                    });
            p.returns("chunk", (word, n), expected);
        }
        let expected = bytes.utf8_chunks().fold(0u32, |a, x| {
            a * 32 + x.valid().len() as u32 * 4 + x.invalid().len() as u32
        });
        p.returns("segments", (word,), expected);
        p.rejects("chunk", (word, 5u32));
    }
}
