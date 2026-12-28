//! Independent oracle for the decoded Wasm. Find the longest complete
//! prefix by partitioning the bytes into scalars. Only then inspect the
//! first incomplete or malformed scalar following that prefix.
use super::*;
use wasmparser::Operator;

const DIAGNOSTIC: &str = r#"
    let bytes = a.to_be_bytes();
    match str::from_utf8(&bytes) {
        Ok(s) => 64 + s.as_bytes()[3] as u32,
        Err(e) => 8 * (e.valid_up_to() as u32) + (e.error_len().unwrap_or(7) as u32),
    }
"#;

fn observation(raw: &BV) -> BV {
    let [a, b, c, d] = [56, 48, 40, 32].map(|i| raw.extract(i + 7, i).zero_ext(24));
    let range = |x: &BV, lo, hi| Bool::and(&[x.bvuge(u32v(lo)), x.bvule(u32v(hi))]);
    let ascii = |x: &BV| x.bvult(u32v(128));
    let trail = |x: &BV| range(x, 0x80, 0xbf);
    let lead = |x: &BV| range(x, 0xc2, 0xf4);
    let first = |x: &BV, y: &BV| {
        Bool::and(&[
            lead(x),
            trail(y),
            x.eq(u32v(0xe0)).implies(y.bvuge(u32v(0xa0))),
            x.eq(u32v(0xed)).implies(y.bvult(u32v(0xa0))),
            x.eq(u32v(0xf0)).implies(y.bvuge(u32v(0x90))),
            x.eq(u32v(0xf4)).implies(y.bvult(u32v(0x90))),
        ])
    };
    let pair = |x: &BV, y: &BV| Bool::and(&[range(x, 0xc2, 0xdf), trail(y)]);
    let triple = |x: &BV, y: &BV, z: &BV| Bool::and(&[range(x, 0xe0, 0xef), first(x, y), trail(z)]);
    // Prefixes with exactly two, three or four complete bytes.
    let two = Bool::or(&[Bool::and(&[ascii(&a), ascii(&b)]), pair(&a, &b)]);
    let three = Bool::or(&[
        Bool::and(&[two.clone(), ascii(&c)]),
        Bool::and(&[ascii(&a), pair(&b, &c)]),
        triple(&a, &b, &c),
    ]);
    let four = Bool::or(&[
        Bool::and(&[three.clone(), ascii(&d)]),
        Bool::and(&[two.clone(), pair(&c, &d)]),
        Bool::and(&[ascii(&a), triple(&b, &c, &d)]),
        Bool::and(&[a.bvuge(u32v(0xf0)), first(&a, &b), trail(&c), trail(&d)]),
    ]);

    // After the longest complete prefix no further scalar can fit.
    // Missing continuations use 7, distinct from every Some length.
    let tail = |offset: u32, n: BV| u32v(offset * 8).bvadd(n);
    let one = u32v(1);
    let none = u32v(7);
    let at3 = tail(3, lead(&d).ite(&none, &one));
    let at2 = tail(2, first(&c, &d).ite(&none, &one));
    let at1 = tail(1, first(&b, &c).ite(&trail(&d).ite(&none, &u32v(2)), &one));
    let at0 = first(&a, &b).ite(&trail(&c).ite(&u32v(3), &u32v(2)), &one);
    let error = three.ite(&at3, &two.ite(&at2, &ascii(&a).ite(&at1, &at0)));
    four.ite(&d.bvadd(u32v(64)), &error)
}

#[test]
fn every_prefix_length_distinguishes_truncation_and_the_first_bad_byte() {
    let xs = args();
    let answer = observation(&xs[0]).concat(u32v(4));
    expect_memory(
        "UTF-8 longest complete prefix, error_len or final byte",
        DIAGNOSTIC,
        "u32",
        answer.clone(),
        Bool::from_bool(false),
    );

    // Relax E0's lower limit by exactly one. E0 9F 80 41 must fail
    // after its first byte even though the remaining bytes fit a scalar.
    let mut bytes = kernel("u32", DIAGNOSTIC);
    views::mutate_one(
        &mut bytes,
        |op| matches!(op, Operator::I64Const { value: 0xa0 }),
        &[0x42, 0xa0, 0x01],
        &[0x42, 0x9f, 0x01],
    );
    let wrong = inequivalence(
        Module::parse(&bytes).run("run", &xs),
        Outcome {
            word: answer,
            trap: valid(&xs).not(),
        },
    );
    let witness = Bool::and(&[
        valid(&xs),
        xs[0].extract(63, 32).eq(u32v(0xe09f_8041)),
        wrong,
    ]);
    assert_eq!(memory_solver_for(witness).check(), SatResult::Sat);
}

#[test]
fn repeated_checks_in_one_caller_keep_separate_inputs_and_empty_defaults() {
    let xs = args();
    let len = |x: &BV| observation(x).bvuge(u32v(64)).ite(&u32v(4), &u32v(0));
    let answer = len(&xs[0]).bvmul(u32v(8)).bvadd(len(&xs[1]));
    expect_memory(
        "two independent UTF-8 defaults",
        r#"let x=a.to_be_bytes();let y=b.to_be_bytes();
           let first=str::from_utf8(&x).unwrap_or("");
           let second=str::from_utf8(&y).unwrap_or("");
           8 * (first.len() as u32) + (second.len() as u32)"#,
        "u32",
        answer.concat(u32v(4)),
        Bool::from_bool(false),
    );
}

// Form the reference by querying core::str on every possible single
// byte. The SMT check still quantifies over all three raw input words.
#[test]
fn one_byte_checks_match_rust_and_preserve_input_evaluation() {
    let xs = args();
    let payload = xs[0].extract(39, 32);
    let mut reference = u32v(0);
    for value in u8::MIN..=u8::MAX {
        let observation = match std::str::from_utf8(&[value]) {
            Ok(s) => 64 + u32::from(s.as_bytes()[0]),
            Err(e) => 8 * e.valid_up_to() as u32 + e.error_len().unwrap_or(7) as u32,
        };
        reference = payload
            .eq(BV::from_u64(value.into(), 8))
            .ite(&u32v(256 + observation), &reference);
    }
    let code = r#"
        let mut count=0u32;
        let answer=match str::from_utf8(&[{ count+=1; a as u8 }]) {
            Ok(s) => 64 + s.as_bytes()[0] as u32,
            Err(e) => 8 * (e.valid_up_to() as u32) + (e.error_len().unwrap_or(7) as u32),
        };
        256*count+answer
    "#;
    let answer = reference.concat(u32v(4));
    expect_memory(
        "fixed byte, complete input and exact diagnostics",
        code,
        "u32",
        answer.clone(),
        Bool::from_bool(false),
    );

    let mut bytes = kernel("u32", code);
    // Permit 0x80 as ASCII. The only input that changes is the first
    // continuation code, previously rejected as a malformed singleton.
    let limit = (128i64 << 32) | 4;
    views::mutate_one(
        &mut bytes,
        |op| matches!(op, Operator::I64Const { value } if *value == limit),
        &[0x42, 0x84, 0x80, 0x80, 0x80, 0x80, 0x10],
        &[0x42, 0x84, 0x80, 0x80, 0x80, 0x90, 0x10],
    );
    let wrong = inequivalence(
        Module::parse(&bytes).run("run", &xs),
        Outcome {
            word: answer,
            trap: valid(&xs).not(),
        },
    );
    assert_eq!(
        memory_solver_for(Bool::and(&[
            valid(&xs),
            payload.eq(BV::from_u64(128, 8)),
            wrong
        ]))
        .check(),
        SatResult::Sat
    );
}

#[test]
fn one_byte_capacity_still_allows_an_empty_slice() {
    let xs = args();
    let length = xs[2].extract(63, 32);
    let value = xs[0].extract(39, 32).zero_ext(24);
    let answer = length
        .eq(u32v(0))
        .ite(&u32v(0), &value.bvult(u32v(128)).ite(&u32v(1), &u32v(2)));
    expect_memory(
        "upper bound one is not an exact length",
        "let data=[a as u8]; match str::from_utf8(&data[..n as usize]) { Ok(s)=>s.len() as u32, Err(_)=>2u32 }",
        "u32",answer.concat(u32v(4)),length.bvugt(u32v(1)),
    );
}

const PAIR: &str = r#"
    let mut trace=0u32;
    let status=match str::from_utf8(&[
        { trace=trace*10+1; a as u8 },
        { trace=trace*10+2; b as u8 },
    ]) {
        Ok(s) => 64 + 256 * s.as_bytes()[0] as u32 + s.as_bytes()[1] as u32,
        Err(e) => 8 * e.valid_up_to() as u32 + e.error_len().unwrap_or(7) as u32,
    };
    assert!(trace==12);
    status
"#;

fn tag(n: u32) -> i64 {
    (i64::from(n) << 32) | 4
}

#[test]
fn two_bytes_preserve_relative_error_positions_and_the_incomplete_suffix() {
    // Classify the unpadded pair. No malformed sequence can consume both
    // bytes: a valid first continuation either completes a scalar or
    // reaches end-of-input with more continuations required.
    let xs = args();
    let a = xs[0].extract(39, 32).zero_ext(24);
    let b = xs[1].extract(39, 32).zero_ext(24);
    let range = |x: &BV, lo, hi| Bool::and(&[x.bvuge(u32v(lo)), x.bvule(u32v(hi))]);
    let ascii = a.bvult(u32v(128));
    let complete = ascii.ite(
        &b.bvult(u32v(128)),
        &Bool::and(&[range(&a, 0xc2, 0xdf), range(&b, 0x80, 0xbf)]),
    );
    let truncated = Bool::or(&[
        Bool::and(&[a.eq(u32v(0xe0)), range(&b, 0xa0, 0xbf)]),
        Bool::and(&[range(&a, 0xe1, 0xec), range(&b, 0x80, 0xbf)]),
        Bool::and(&[a.eq(u32v(0xed)), range(&b, 0x80, 0x9f)]),
        Bool::and(&[range(&a, 0xee, 0xef), range(&b, 0x80, 0xbf)]),
        Bool::and(&[a.eq(u32v(0xf0)), range(&b, 0x90, 0xbf)]),
        Bool::and(&[range(&a, 0xf1, 0xf3), range(&b, 0x80, 0xbf)]),
        Bool::and(&[a.eq(u32v(0xf4)), range(&b, 0x80, 0x8f)]),
    ]);
    let error = ascii.ite(
        &range(&b, 0xc2, 0xf4).ite(&u32v(15), &u32v(9)),
        &truncated.ite(&u32v(7), &u32v(1)),
    );
    let ok = a.bvmul(u32v(256)).bvadd(&b).bvadd(u32v(64));
    let answer = complete.ite(&ok, &error).concat(u32v(4));
    let bytes = kernel("u32", PAIR);
    let actual = Module::parse(&bytes).run("run", &xs);
    require_unsat(
        "every pair, with ordered single evaluation and exact diagnostics",
        memory_solver_for(inequivalence(
            actual,
            Outcome {
                word: answer.clone(),
                trap: valid(&xs).not(),
            },
        )),
    );

    // Relax F4's first-continuation upper bound by one. The mutation
    // turns F4 90 from a length-one error into an incomplete sequence.
    let mut changed = bytes.clone();
    views::mutate_one(
        &mut changed,
        |op| matches!(op, Operator::I64Const { value: 0x8f }),
        &[0x42, 0x8f, 0x01],
        &[0x42, 0x90, 0x01],
    );
    let wrong = Module::parse(&changed).run("run", &xs);
    let solver = memory_solver_for(Bool::and(&[
        valid(&xs),
        a.eq(u32v(0xf4)),
        b.eq(u32v(0x90)),
        wrong.trap.not(),
        wrong.word.ne(&answer),
        wrong.word.eq(word(tag(7) as u64)),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    assert_eq!(fixed::try_replay(&bytes, input).unwrap(), tag(1));
    assert_eq!(fixed::try_replay(&changed, input).unwrap(), tag(7));
}

#[test]
fn implicit_text_edges_never_skip_an_explicit_boundary_or_its_effects() {
    let [a, b, n] = args().map(|v| v.extract(63, 32));
    let byte = |x: BV| x.bvand(u32v(255));
    let [a, b] = [a, b].map(byte);
    let ascii = Bool::and(&[a.bvult(u32v(128)), b.bvult(u32v(128))]);
    let pair = Bool::and(&[
        a.bvuge(u32v(0xc2)),
        a.bvule(u32v(0xdf)),
        b.bvuge(u32v(0x80)),
        b.bvule(u32v(0xbf)),
    ]);
    // Invalid input selects the empty string. Position one belongs to
    // the interior of the only scalar when the two bytes form a pair.
    let accepted = Bool::or(&[
        n.eq(u32v(0)),
        Bool::and(&[n.eq(u32v(1)), ascii.clone()]),
        Bool::and(&[n.eq(u32v(2)), Bool::or(&[ascii, pair])]),
    ]);
    expect_memory(
        "empty and nonempty str, both directions, exactly one visit per bound",
        r#"let data=[a as u8,b as u8];
           let s=str::from_utf8(&data).unwrap_or("");
           let mut visits=0u32;
           let left=s.get(..{visits+=1;n as usize}).is_some();
           let right=s.get({visits+=1;n as usize}..).is_some();
           assert!(visits==2 && left==right && s.get(..).is_some());
           left"#,
        "bool",
        flag(accepted, 64),
        Bool::from_bool(false),
    );
}

#[test]
fn mutable_prefixes_never_write_through_continuations_or_out_of_bounds() {
    let bytes = kernel(
        "u32",
        r#"let mut data=[a as u8,b as u8];
           let s=str::from_utf8_mut(&mut data).unwrap();
           let mut state=0u32;
           if let Some(prefix)=s.get_mut(..n as usize) {
               prefix.make_ascii_lowercase();
               state=1;
           }
           state*65536 + 256 * data[0] as u32 + data[1] as u32"#,
    );
    let run = |a, b, n| fixed::try_replay(&bytes, [tag(a), tag(b), tag(n)]);
    assert_eq!(run(65, 66, 0).unwrap(), tag(0x1_4142));
    assert_eq!(run(65, 66, 1).unwrap(), tag(0x1_6142));
    assert_eq!(run(65, 66, 2).unwrap(), tag(0x1_6162));
    assert_eq!(run(65, 66, u32::MAX).unwrap(), tag(0x4142));
    assert_eq!(run(0xc3, 0xa9, 1).unwrap(), tag(0xc3a9));
    assert_eq!(run(0xc3, 0xa9, 2).unwrap(), tag(0x1_c3a9));
    assert!(run(0x80, 65, 0).is_err());
}

#[test]
fn all_mutable_pairs_match_rust_including_unchanged_bytes_after_failure() {
    use wasmi::{Engine, Linker, Store};
    let bytes = kernel(
        "u32",
        r#"let mut row=[a as u8,b as u8];
           let check=str::from_utf8_mut(&mut row);
           let status=match check {
               Ok(s)=>{s.make_ascii_lowercase();64u32},
               Err(e)=>8 * e.valid_up_to() as u32 + e.error_len().unwrap_or(7) as u32,
           };
           status*65536 + 256 * row[0] as u32 + row[1] as u32"#,
    );
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, &bytes[..]).unwrap();
    let mut store = Store::new(&engine, ());
    let run = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap()
        .get_typed_func::<(i64, i64, i64), i64>(&store, "run")
        .unwrap();
    // Reuse the instance, including its memory, across all possible pairs.
    for pair in u16::MIN..=u16::MAX {
        let [a, b] = pair.to_be_bytes();
        let mut row = [a, b];
        let status = match std::str::from_utf8_mut(&mut row) {
            Ok(s) => {
                s.make_ascii_lowercase();
                64
            }
            Err(e) => 8 * e.valid_up_to() as u32 + e.error_len().unwrap_or(7) as u32,
        };
        let expected = tag((status << 16) | u32::from(u16::from_be_bytes(row)));
        let args = (tag(a.into()), tag(b.into()), tag(0));
        assert_eq!(run.call(&mut store, args).unwrap(), expected, "{pair:04x}");
    }
}

#[test]
fn mutable_fixed_owners_preserve_the_prefix_and_complete_text() {
    let xs = args();
    let byte = xs[0].extract(39, 32).zero_ext(24);
    let lead = Bool::and(&[byte.bvuge(u32v(0xc2)), byte.bvule(u32v(0xf4))]);
    let one = byte
        .bvult(u32v(128))
        .ite(&byte.bvadd(u32v(64)), &lead.ite(&u32v(7), &u32v(1)));
    for (row, last, answer) in [
        ("[a as u8]", 0, one),
        ("a.to_be_bytes()", 3, observation(&xs[0])),
    ] {
        let body = format!(
            r#"let mut row={row};
            let check=str::from_utf8_mut(&mut row);
            match check {{
                Ok(s)=>64 + s.as_bytes()[{last}] as u32,
                Err(e)=>8 * e.valid_up_to() as u32 + e.error_len().unwrap_or(7) as u32,
            }}"#
        );
        expect_memory(
            &format!("mutable UTF-8 diagnostics for {row}"),
            &body,
            "u32",
            answer.concat(u32v(4)),
            Bool::from_bool(false),
        );
    }
}

#[test]
fn mutable_windows_observe_actual_length_and_write_back_at_the_offset() {
    let bytes = kernel(
        "u32",
        r#"let mut data=[76u8,a as u8,b as u8,82u8];
           let s=str::from_utf8_mut(&mut data[1..n as usize]).unwrap();
           s.make_ascii_lowercase();
           u32::from_be_bytes(data)"#,
    );
    // Keep an invalid byte just beyond a valid prefix. The empty slice
    // and shortened prefix must neither read nor overwrite that byte.
    let run = |b, end| fixed::try_replay(&bytes, [tag(65), tag(b), tag(end)]);
    assert_eq!(run(0x80, 1).unwrap(), tag(0x4c41_8052));
    assert_eq!(run(0x80, 2).unwrap(), tag(0x4c61_8052));
    assert!(run(0x80, 3).is_err());
    assert_eq!(run(66, 3).unwrap(), tag(0x4c61_6252));
    assert_eq!(run(66, 4).unwrap(), tag(0x4c61_6272));
    assert!(run(66, 0).is_err());
    assert!(run(66, 5).is_err());
}
