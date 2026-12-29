//! The standalone kernels have no imports. Every ABI word is free,
//! including discarded payload bits and malformed tags and minors.
use super::*;
use wasm_encoder::{Encode, Instruction};
use wasmparser::{Operator, Parser, Payload};

// Replace exactly one decoded instruction without moving subsequent code.
pub(super) fn replace_constant(bytes: &mut [u8], before: i64, after: i64) {
    let mut sites = Vec::new();
    for section in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = section.unwrap() {
            for step in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (op, at) = step.unwrap();
                if matches!(op, Operator::I64Const { value } if value == before) {
                    sites.push(at);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let mut original = Vec::new();
    let mut replacement = Vec::new();
    Instruction::I64Const(before).encode(&mut original);
    Instruction::I64Const(after).encode(&mut replacement);
    let slot = &mut bytes[sites[0]..sites[0] + original.len()];
    assert_eq!(slot, original.as_slice());
    slot.copy_from_slice(&replacement);
}

fn fold(raw: &BV) -> BV {
    let byte = raw.extract(39, 32);
    let mut result = byte.clone();
    // Rust's finite map, including the identity outside its changed set.
    for n in 0..=u8::MAX {
        let lowered = n.to_ascii_lowercase();
        if lowered != n {
            result = byte
                .eq(BV::from_u64(n.into(), 8))
                .ite(&BV::from_u64(lowered.into(), 8), &result);
        }
    }
    result
}

#[test]
fn case_insensitive_equality_compares_two_independently_folded_bytes() {
    let inputs = ["ascii_left", "ascii_right"].map(|s| BV::new_const(s, 64));
    let [x, y] = &inputs;
    let differs = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &inputs),
            Outcome {
                word: flag(fold(x).eq(fold(y)), 64),
                trap: Bool::or(&[x.extract(31, 0).ne(u32v(4)), y.extract(31, 0).ne(u32v(4))]),
            },
        )
    };
    let mut bytes = compile(
        "a:u32,b:u32",
        "bool",
        "let x=a as u8;let y=b as u8;x.eq_ignore_ascii_case(&y)",
    );
    unsat("ASCII equality on every pair of bytes", differs(&bytes));

    // Keep every bit significant, even for letters. The known witness
    // must differ on the returned Bool, with both arguments well formed.
    replace_constant(&mut bytes, !32, -1);
    let wrong = Bool::and(&[
        x.eq(u32v(b'A'.into()).concat(u32v(4))),
        y.eq(u32v(b'a'.into()).concat(u32v(4))),
        differs(&bytes),
    ]);
    assert_eq!(solver_for(wrong).check(), SatResult::Sat);
}

#[test]
fn escape_width_matches_each_rust_byte_and_rejects_wrapped_shift_counts() {
    let x = BV::new_const("ascii_byte", 64);
    let byte = x.extract(39, 32);
    let mut widths = u32v(0);
    for n in 0..=u8::MAX {
        let len = n.escape_ascii().len() as u32;
        widths = byte.eq(BV::from_u64(n.into(), 8)).ite(&u32v(len), &widths);
    }
    let differs = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", std::slice::from_ref(&x)),
            Outcome {
                word: widths.concat(u32v(4)),
                trap: x.extract(31, 0).ne(u32v(4)),
            },
        )
    };
    let mut bytes = compile(
        "a:u32",
        "u32",
        "let x=a as u8;x.escape_ascii().count() as u32",
    );
    unsat("ASCII escape width for every byte", differs(&bytes));

    // A bound of 127 aliases the printable I (73) with a tab (9).
    replace_constant(&mut bytes, 64, 127);
    let wrong = Bool::and(&[x.eq(u32v(b'I'.into()).concat(u32v(4))), differs(&bytes)]);
    assert_eq!(solver_for(wrong).check(), SatResult::Sat);
}

#[test]
fn signed_byte_snapshots_reuse_the_original_word_only_until_its_next_write() {
    let x = BV::new_const("signed_ascii", 64);
    let expected = fold(&x).zero_ext(24).concat(u32v(4));
    let differs = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", std::slice::from_ref(&x)),
            Outcome {
                word: expected.clone(),
                trap: x.extract(31, 0).ne(u32v(5)),
            },
        )
    };
    for expression in [
        "(a as u8).to_ascii_lowercase() as u32",
        "let mut x=a as u8; x.make_ascii_lowercase(); x as u32",
    ] {
        let mut bytes = compile("a:i32", "u32", expression);
        for section in Parser::new(0).parse_all(&bytes) {
            if let Payload::CodeSectionEntry(body) = section.unwrap() {
                for operation in body.get_operators_reader().unwrap() {
                    assert!(
                        !matches!(operation.unwrap(), Operator::I64Const{value} if value==255i64<<32 || value==!0xffff_ffffi64),
                        "{expression}"
                    );
                }
            }
        }
        unsat(expression, differs(&bytes));
        // A shift by 23 reads one bit from outside the byte and loses its low bit.
        replace_constant(&mut bytes, 24, 23);
        let wrong = Bool::and(&[x.eq(u32v(0xffff_ff41).concat(u32v(5))), differs(&bytes)]);
        assert_eq!(solver_for(wrong).check(), SatResult::Sat);
    }
}
