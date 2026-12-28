//! Compare byte positions and decoded integer words separately. A round
//! trip alone would miss two adapters making the same ordering mistake.
use super::*;
use wasmparser::{Operator, Parser, Payload};

#[test]
fn every_byte_index_of_a_signed_or_unsigned_big_endian_array() {
    let [a, _, n] = args().map(|x| x.extract(63, 32));
    for (ty, size) in [("u16", 2), ("i16", 2), ("u32", 4), ("i32", 4)] {
        let mut selected = u32v(0);
        for i in 0..size {
            let bit = (size - 1 - i) * 8;
            let byte = a.extract(bit + 7, bit).zero_ext(24);
            selected = n.eq(u32v(i)).ite(&byte, &selected);
        }
        expect_memory(
            &format!("{ty} big-endian byte at every index"),
            &format!("let row=(a as {ty}).to_be_bytes();row[n as usize] as u32"),
            "u32",
            selected.concat(u32v(4)),
            n.bvuge(u32v(size)),
        );
    }
}

#[test]
fn arbitrary_byte_patterns_decode_with_the_correct_sign_and_return_tag() {
    let a = args()[0].extract(63, 32);
    for (ty, size, signed) in [
        ("u16", 2, false),
        ("i16", 2, true),
        ("u32", 4, false),
        ("i32", 4, true),
    ] {
        let bytes = if size == 2 {
            "[a as u8,(a>>8) as u8]"
        } else {
            "[a as u8,(a>>8) as u8,(a>>16) as u8,(a>>24) as u8]"
        };
        for order in ["le", "be"] {
            let mut value = a.extract(8 * size - 1, 0);
            if order == "be" {
                value = a.extract(7, 0);
                for i in 1..size {
                    value = value.concat(a.extract(i * 8 + 7, i * 8));
                }
            }
            if size == 2 {
                value = if signed {
                    value.sign_ext(16)
                } else {
                    value.zero_ext(16)
                };
            }
            let (output, tag) = if signed { ("i32", 5) } else { ("u32", 4) };
            expect_memory(
                &format!("{ty} from {order} bytes"),
                &format!("let row={bytes};{ty}::from_{order}_bytes(row) as {output}"),
                output,
                value.concat(u32v(tag)),
                Bool::from_bool(false),
            );
        }
    }
}

#[test]
fn words_survive_later_allocations_and_the_next_trip_of_the_loop() {
    let [a, _, n] = args().map(|x| x.extract(63, 32));
    // The second write occurs before reading the previous trip's result.
    expect_memory(
        "two big-endian snapshots and the initial caller array",
        r#"let mut previous=n.to_be_bytes();
           let source=[a,b];
           let mut sum=0u32;
           for part in source.chunks(1) {
               let next=part[0].to_be_bytes();
               sum=sum.wrapping_add(u32::from_be_bytes(previous));
               previous=next;
           }
           sum"#,
        "u32",
        n.bvadd(&a).concat(u32v(4)),
        Bool::from_bool(false),
    );
}

#[test]
fn payload_byte_loads_keep_the_full_memory_boundary_even_without_alignment() {
    // Separately discharge the read-width refinement for *arbitrary*
    // stored words, including corrupted tags and noncanonical high bits.
    // All additions to the effective address are mathematical, not wasm32
    // wrapping additions. The final slot still uses a complete word load.
    let address = BV::new_const("address", 32).zero_ext(1);
    let within = |end: u64| {
        address
            .bvadd(BV::from_u64(end, 33))
            .bvule(BV::from_u64(65536, 33))
    };
    let raw = BV::new_const("slot", 64);
    let byte = raw.extract(39, 32).zero_ext(56);
    for (n, body) in [
        (2, "let r=[a as u8,b as u8];u16::from_le_bytes(r) as u32"),
        (
            4,
            "let r=[a as u8,b as u8,n as u8,42u8];u32::from_be_bytes(r)",
        ),
    ] {
        // Each closed kernel builds its array by stores. The only loads
        // are the decoder itself, including when inlined in the method.
        let wasm = kernel("u32", body);
        let mut loads = vec![];
        for section in Parser::new(0).parse_all(&wasm) {
            if let Payload::CodeSectionEntry(f) = section.unwrap() {
                for op in f.get_operators_reader().unwrap() {
                    match op.unwrap() {
                        Operator::I64Load8U { memarg } => loads.push((memarg.offset, 1)),
                        Operator::I64Load { memarg } => loads.push((memarg.offset, 8)),
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(loads.len(), n as usize);
        let actual = loads
            .iter()
            .map(|(offset, len)| within(offset + len))
            .collect::<Vec<_>>();
        let mut problems = vec![Bool::and(&actual).xor(within(8 * n))];
        for (i, (offset, len)) in loads.into_iter().enumerate() {
            let relative = offset.checked_sub(8 * i as u64).unwrap();
            let loaded = if len == 8 {
                assert_eq!(relative, 0);
                raw.bvand(word(255 << 32))
            } else {
                assert!(relative < 8);
                let bit = 8 * relative as u32;
                raw.extract(bit + 7, bit).zero_ext(56).bvshl(word(32))
            };
            problems.push(loaded.ne(byte.bvshl(word(32))));
        }
        unsat(
            &format!("{n} byte positions, tags and address bounds"),
            Bool::or(&problems),
        );
    }
}

fn replay_difference(bytes: &[u8], changed: &[u8], answer: BV, guard: Bool) {
    let xs = args();
    let bad = Module::parse(changed).run("run", &xs);
    let solver = memory_solver_for(Bool::and(&[
        valid(&xs),
        guard,
        bad.trap.not(),
        bad.word.ne(&answer),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    let expected = model.eval(&answer, true).unwrap().as_u64().unwrap() as i64;
    assert_eq!(fixed::try_replay(bytes, input).unwrap(), expected);
    assert_ne!(fixed::try_replay(changed, input).unwrap(), expected);
}

#[test]
fn reading_a_tag_or_overwriting_the_first_byte_changes_the_result() {
    let [a, b, n] = args().map(|x| x.extract(63, 32));
    let bytes = kernel(
        "u32",
        "let row=[a as u8,b as u8,n as u8,42u8];u32::from_be_bytes(row)",
    );
    let mut changed = bytes.clone();
    // Use the first word's low tag instead of its byte payload.
    views::mutate_one(
        &mut changed,
        |op| matches!(op,Operator::I64Load8U{memarg} if memarg.offset==4),
        &[0x31, 0, 4],
        &[0x31, 0, 0],
    );
    let answer = a
        .extract(7, 0)
        .concat(b.extract(7, 0))
        .concat(n.extract(7, 0))
        .concat(BV::from_u64(42, 8))
        .concat(u32v(4));
    replay_difference(&bytes, &changed, answer, Bool::from_bool(true));

    let bytes = kernel("u32", "let data=a.to_be_bytes();data[n as usize] as u32");
    let mut changed = bytes.clone();
    // The last store now clobbers the first payload.
    views::mutate_one(
        &mut changed,
        |op| matches!(op,Operator::I64Store{memarg} if memarg.offset==24),
        &[0x37, 3, 24],
        &[0x37, 3, 0],
    );
    let first = a.extract(31, 24).zero_ext(24).concat(u32v(4));
    replay_difference(&bytes, &changed, first, n.eq(u32v(0)));
}
