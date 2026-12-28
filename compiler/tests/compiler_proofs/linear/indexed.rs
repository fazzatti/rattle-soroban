//! Execute the checked private load in the emitted module, independently
//! of any replayed assertion. The three arguments are arbitrary Val words.
use super::*;
use std::cell::Cell;
use wasmparser::Operator;

#[test]
fn the_retained_check_subsumes_the_assertion_for_arbitrary_address_and_index_words() {
    // Compare index and length as encoded for the typed comparison.
    // Include malformed index tags and arbitrary, even unaligned addresses.
    let base = BV::new_const("descriptor", 64);
    let index = BV::new_const("raw_index", 64);
    let len = base.extract(63, 32).concat(u32v(4));
    let saturated = index.bvor(word(0xffff_ffff));
    unsat(
        "a successful private index check implies the discarded assertion",
        Bool::and(&[index.bvuge(&len), saturated.bvult(&base)]),
    );
}

#[test]
fn a_nonzero_address_does_not_admit_index_zero_on_an_empty_slice() {
    let bytes = kernel("u32", "let row=[a,b];let part=&row[1..n as usize];part[0]");
    let xs = args();
    let end = xs[2].extract(63, 32);
    let expected = Outcome {
        word: xs[1].clone(),
        trap: Bool::or(&[valid(&xs).not(), end.ne(u32v(2))]),
    };
    require_unsat(
        "empty range within its backing allocation",
        memory_solver_for(inequivalence(
            Module::parse(&bytes).run("run", &xs),
            expected,
        )),
    );

    // Saturating the index low half makes index == len fail even when
    // the slice starts at byte 8. AND instead of OR leaves the raw u32
    // zero (4) below that address and exposes the next word in the row.
    let mut changed = bytes.clone();
    let mask = Cell::new(false);
    views::mutate_one(
        &mut changed,
        |op| {
            let previous = mask.replace(matches!(op, Operator::I64Const { value: 0xffff_ffff }));
            previous && matches!(op, Operator::I64Or)
        },
        &[0x84], // i64.or
        &[0x83], // i64.and
    );
    let bad = Module::parse(&changed).run("run", &xs);
    let solver = memory_solver_for(Bool::and(&[
        valid(&xs),
        end.eq(u32v(1)),
        xs[0].ne(&xs[1]),
        bad.trap.not(),
        bad.word.eq(&xs[1]),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    assert!(fixed::try_replay(&bytes, input).is_err());
    assert_eq!(fixed::try_replay(&changed, input).unwrap(), input[1]);
}

#[test]
fn a_saved_byte_index_and_a_word_update_keep_their_exact_trap_domains() {
    let [a, b, n] = args();
    let end = n.extract(63, 32);
    let at = a.extract(63, 32);
    let selected = at.eq(u32v(0)).ite(&a, &b);
    expect_memory(
        "computed index in a dynamic byte prefix",
        "let row=[a as u8,b as u8]; let part=&row[..n as usize]; part[a as usize] as u32",
        "u32",
        selected.extract(39, 32).zero_ext(24).concat(u32v(4)),
        Bool::or(&[end.bvugt(u32v(2)), at.bvuge(&end)]),
    );
    expect_memory(
        "compound assignment through a suffix preserves the original snapshot",
        "let mut row=[a,b];let old=row;let part=&mut row[1..n as usize];
         part[0]^=a;row[1]^old[1]",
        "u32",
        a,
        end.ne(u32v(2)),
    );
}

#[test]
fn a_constant_owner_offset_does_not_prove_the_dynamic_slice_nonempty() {
    let mut wasm = kernel(
        "u32",
        "let row=[a,b];let cut=&row[..n as usize]; row[1]^cut[0]",
    );
    let xs = args();
    let [a, b, n] = xs.each_ref().map(|v| v.extract(63, 32));
    let valid_range = Bool::and(&[n.bvuge(u32v(1)), n.bvule(u32v(2))]);
    let mismatch = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &xs),
            Outcome {
                word: a.bvxor(&b).concat(u32v(4)),
                trap: Bool::or(&[valid(&xs).not(), valid_range.not()]),
            },
        )
    };
    require_unsat(
        "fixed index alongside a possibly empty prefix",
        memory_solver_for(mismatch(&wasm)),
    );
    let original = wasm.clone();
    views::mutate_one(
        &mut wasm,
        |op| matches!(op,Operator::I64Load{memarg} if memarg.offset==8),
        &[0x29, 3, 8],
        &[0x29, 3, 0],
    );
    let solver = memory_solver_for(Bool::and(&[
        valid(&xs),
        valid_range.clone(),
        mismatch(&wasm),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    let good = fixed::try_replay(&original, input).unwrap();
    assert_ne!(good, fixed::try_replay(&wasm, input).unwrap());
}

#[test]
fn forward_and_reverse_chunks_advance_by_the_width_actually_yielded() {
    let [a, b, w] = args().map(|v| v.extract(63, 32));
    for (method, first, last, exact) in [
        ("chunks", &a, &b, false),
        ("rchunks", &b, &a, false),
        ("chunks_exact", &a, &b, true),
        ("rchunks_exact", &b, &a, true),
    ] {
        let pair = first.bvmul(u32v(17)).bvadd(last);
        let one = if exact {
            w.eq(u32v(2)).ite(&a, &u32v(0))
        } else {
            a.clone()
        };
        let result = w.eq(u32v(1)).ite(&pair, &one);
        expect_memory(
            &format!("{method} uses the saved endpoint over two words"),
            &format!("let row=[a,b];row.{method}(n as usize).fold(0u32,|s,v|s.wrapping_mul(17).wrapping_add(v[0]))"),
            "u32",result.concat(u32v(4)),w.eq(u32v(0)));
    }
    for method in ["chunks_mut", "rchunks_mut"] {
        let both = a.bvxor(&b);
        expect_memory(
            &format!("{method} updates only the first word of each region"),
            &format!(
                "let mut row=[a,b]; row.{method}(n as usize).for_each(|v|v[0]^=1);row[0]^row[1]"
            ),
            "u32",
            w.eq(u32v(1))
                .ite(&both, &both.bvxor(u32v(1)))
                .concat(u32v(4)),
            w.eq(u32v(0)),
        );
    }
}
