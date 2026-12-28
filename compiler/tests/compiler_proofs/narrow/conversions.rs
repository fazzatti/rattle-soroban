//! Decode actual Wasm and compare it to an independent interval model.
//! Symbols range over the complete Val word, including malformed minor
//! fields. A failed checked conversion is distinct from both a low-bit
//! cast and the trap produced by unwrapping an error.
use super::*;

fn integer_spec(
    x: &BV,
    source_signed: bool,
    target_signed: bool,
    width: u32,
    unwrap: bool,
) -> Outcome {
    let src_tag = u32v(if source_signed { 5 } else { 4 });
    let dst_tag = u32v(if target_signed { 5 } else { 4 });
    let bad = x.extract(31, 0).ne(src_tag);
    let payload = x.extract(63, 32);
    let number = extend(&payload, source_signed, 64);
    let (min, max) = if target_signed {
        let edge = 1i64 << (width - 1);
        (-edge, edge - 1)
    } else {
        (0, (1i64 << width) - 1)
    };
    let fits = Bool::and(&[
        number.bvsge(BV::from_i64(min, 64)),
        number.bvsle(BV::from_i64(max, 64)),
    ]);
    // On success the mathematical value is unchanged and representable
    // in the selected 32-bit carrier, independent of the discarded width.
    let value = payload.concat(dst_tag);
    if unwrap {
        Outcome {
            word: value,
            trap: Bool::or(&[bad, fits.not()]),
        }
    } else {
        Outcome {
            word: fits.ite(&value, &word(2)),
            trap: bad,
        }
    }
}

#[test]
fn every_word_is_checked_before_a_local_integer_payload_is_extracted() {
    let x = BV::new_const("source_word", 64);
    for (src, signed) in [("u32", false), ("i32", true)] {
        for (dst, out_signed) in [("u32", false), ("i32", true)] {
            for (width, suffix) in [(8, "8"), (16, "16"), (32, "32"), (32, "size")] {
                let target = format!("{}{suffix}", &dst[..1]);
                for unwrap in [false, true] {
                    let (ret, body) = if unwrap {
                        (
                            dst.to_owned(),
                            format!("let n:{target}=a.try_into().unwrap(); n as {dst}"),
                        )
                    } else {
                        (
                            format!("Option<{dst}>"),
                            format!("{target}::try_from(a).ok().map(|n| n as {dst})"),
                        )
                    };
                    let label = format!("{src} -> {target}, unwrap={unwrap}");
                    prove(
                        &label,
                        &compile(&format!("a:{src}"), &ret, &body),
                        std::slice::from_ref(&x),
                        integer_spec(&x, signed, out_signed, width, unwrap),
                    );
                }
            }
        }
    }
}

#[test]
fn numeric_flags_admit_exactly_zero_and_one() {
    let x = BV::new_const("flag_word", 64);
    let n = x.extract(63, 32);
    let value = n
        .eq(u32v(0))
        .ite(&word(0), &n.eq(u32v(1)).ite(&word(1), &word(2)));
    for (src, tag) in [("i32", 5), ("u32", 4)] {
        prove(
            &format!("{src} to bool"),
            &compile(
                &format!("a:{src}"),
                "Option<bool>",
                "bool::try_from(a).ok()",
            ),
            std::slice::from_ref(&x),
            Outcome {
                word: value.clone(),
                trap: x.extract(31, 0).ne(u32v(tag)),
            },
        );
    }
    prove(
        "boolean conversion preserves the guest tag and value",
        &compile("a:bool", "u32", "let digit:u16=a.into();u32::from(digit)"),
        std::slice::from_ref(&x),
        Outcome {
            word: x.extract(31, 0).concat(u32v(4)),
            trap: x.bvugt(word(1)),
        },
    );
}

#[test]
fn unicode_conversion_rejects_surrogates_and_preserves_every_valid_code_point() {
    let x = BV::new_const("unicode_word", 64);
    let n = x.extract(63, 32);
    let valid = Bool::or(&[
        n.bvule(u32v(0xd7ff)),
        Bool::and(&[n.bvuge(u32v(0xe000)), n.bvule(u32v(0x10ffff))]),
    ]);
    for (dst, max) in [
        ("u8", 0xff),
        ("u16", 0xffff),
        ("usize", u32::MAX),
        ("u32", u32::MAX),
    ] {
        let accepted = Bool::and(&[valid.clone(), n.bvule(u32v(max))]);
        let body=format!("let scalar=char::try_from(a).ok()?;let value:{dst}={dst}::try_from(scalar).ok()?; Some(value as u32)");
        prove(
            &format!("u32 to char to {dst}"),
            &compile("a:u32", "Option<u32>", &body),
            std::slice::from_ref(&x),
            Outcome {
                word: accepted.ite(&x, &word(2)),
                trap: x.extract(31, 0).ne(u32v(4)),
            },
        );
    }
}

#[test]
fn accepting_a_ninth_bit_has_a_valid_counterexample() {
    let mut bad = compile(
        "a:u32",
        "Option<u32>",
        "u8::try_from(a).ok().map(|v| v as u32)",
    );
    // Admit the first nine-bit integer, keeping the same LEB length.
    // Leave the actual cast, decoder and tag checks unchanged.
    use wasmparser::{Operator as Op, Parser, Payload};
    let mut sites = Vec::new();
    for section in Parser::new(0).parse_all(&bad) {
        if let Payload::CodeSectionEntry(body) = section.unwrap() {
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            for pair in ops.windows(2) {
                if let [(Op::I64Const { value }, start), (Op::I64GeU, end)] = pair {
                    if *value == 256i64 << 32 {
                        sites.push(*start..*end);
                    }
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let original = bad.clone();
    let mut widened = vec![];
    use wasm_encoder::Encode;
    wasm_encoder::Instruction::I64Const(257i64 << 32).encode(&mut widened);
    bad[sites[0].clone()].copy_from_slice(&widened);
    let x = BV::new_const("mutant_word", 64);
    let observed = Module::parse(&bad).run("run", std::slice::from_ref(&x));
    let mismatch = inequivalence(observed, integer_spec(&x, false, false, 8, false));
    let witness = Bool::and(&[
        x.extract(31, 0).eq(u32v(4)),
        x.extract(63, 32).bvugt(u32v(255)),
        mismatch,
    ]);
    let solver = solver_for(witness);
    assert_eq!(solver.check(), SatResult::Sat);
    let raw = solver
        .get_model()
        .unwrap()
        .eval(&x, true)
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(raw >> 32, 256);
    let replay = |wasm: &[u8]| {
        let engine = wasmi::Engine::default();
        let module = wasmi::Module::new(&engine, wasm).unwrap();
        let mut store = wasmi::Store::new(&engine, ());
        let instance = wasmi::Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
        run.call(&mut store, raw as i64).unwrap() as u64
    };
    assert_eq!(replay(&original), 2);
    assert_eq!(replay(&bad), raw);
}
