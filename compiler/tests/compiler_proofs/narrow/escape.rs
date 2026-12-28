//! Direct description of the escape as a string of constant positions.
//! No CLZ, variable shifts, dynamic indexing or arithmetic digit offsets.
use super::*;

fn character(c: u8) -> BV {
    u32v(c.into())
}

fn rendering(x: &BV, index: &BV) -> BV {
    let hex = b"0123456789abcdef";
    let digits = (0..6)
        .map(|k| {
            let four = x.extract(k * 4 + 3, k * 4);
            (0..15).fold(character(hex[15]), |prev, d| {
                four.eq(BV::from_u64(d as u64, 4))
                    .ite(&character(hex[d]), &prev)
            })
        })
        .collect::<Vec<_>>();
    let mut output = character(b'?');
    for width in (1..=6u32).rev() {
        let mut suffix = index
            .eq(u32v(3 + width))
            .ite(&character(b'}'), &character(b'?'));
        for j in 0..width {
            let digit = &digits[(width - j - 1) as usize];
            suffix = index.eq(u32v(3 + j)).ite(digit, &suffix);
        }
        output = x.bvult(u32v(1 << (4 * width))).ite(&suffix, &output);
    }
    for (pos, &ch) in b"\\u{".iter().enumerate() {
        output = index.eq(u32v(pos as u32)).ite(&character(ch), &output);
    }
    output.concat(u32v(4))
}

#[test]
fn unicode_escape_positions_match_every_scalar_index_and_invalid_word() {
    let args = ["codepoint", "position"].map(|s| BV::new_const(s, 64));
    let [a, b] = &args;
    let x = a.extract(63, 32);
    let expected = rendering(&x, &b.extract(63, 32));
    let trap = Bool::or(&[
        a.extract(31, 0).ne(u32v(4)),
        b.extract(31, 0).ne(u32v(4)),
        x.bvugt(u32v(0x10ffff)),
        Bool::and(&[x.bvuge(u32v(0xd800)), x.bvule(u32v(0xdfff))]),
    ]);
    let differs = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &args),
            Outcome {
                word: expected.clone(),
                trap: trap.clone(),
            },
        )
    };
    let mut bytes = compile(
        "a:u32,b:u32",
        "u32",
        "char::from_u32(a).unwrap().escape_unicode().nth(b as usize).unwrap_or('?') as u32",
    );
    unsat(
        "Unicode escapes for every scalar and index",
        differs(&bytes),
    );

    // A changed hex alphabet spells the final 'f' of \u{af} as 'e'.
    ascii::replace_constant(&mut bytes, 87, 86);
    let wrong = Bool::and(&[
        a.eq(u32v(0xaf).concat(u32v(4))),
        b.eq(u32v(4).concat(u32v(4))),
        differs(&bytes),
    ]);
    assert_eq!(solver_for(wrong).check(), SatResult::Sat);
}

#[test]
fn default_second_character_handles_plain_short_and_full_forms() {
    let raw = BV::new_const("escaped_ascii", 64);
    let ascii = raw.extract(38, 32);
    let mut expected = u32v(0);
    for ch in 0..=127u8 {
        let second = char::from(ch).escape_default().nth(1).unwrap_or('?');
        expected = ascii
            .eq(BV::from_u64(ch.into(), 7))
            .ite(&u32v(second as u32), &expected);
    }
    prove(
        "second position in every ASCII default char escape",
        &compile(
            "a:u32",
            "u32",
            "char::from_u32(a&127).unwrap().escape_default().nth(1).unwrap_or('?') as u32",
        ),
        std::slice::from_ref(&raw),
        Outcome {
            word: expected.concat(u32v(4)),
            trap: raw.extract(31, 0).ne(u32v(4)),
        },
    );
}
