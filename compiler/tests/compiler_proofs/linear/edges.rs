//! Edge reads and comparisons must keep their short-circuit bounds.
//! Validate the actual slice descriptors including nonzero base offsets.
use super::*;
use wasm_encoder::{Encode, Instruction};
use wasmparser::Operator;

#[test]
fn the_last_word_subtracts_only_after_the_empty_case() {
    let mut bytes = kernel(
        "Option<u32>",
        "let row=[a,b]; let part=&row[..n as usize]; part.last().copied()",
    );
    let xs = args();
    let n = xs[2].extract(63, 32);
    let mismatch = |bytes: &[u8]| {
        let bad = Bool::or(&[valid(&xs).not(), n.bvugt(u32v(2))]);
        let selected = n.eq(u32v(1)).ite(&xs[0], &xs[1]);
        let answer = n.eq(u32v(0)).ite(&word(2), &selected);
        inequivalence(
            Module::parse(bytes).run("run", &xs),
            Outcome {
                word: answer,
                trap: bad,
            },
        )
    };
    require_unsat(
        "last of a possibly empty prefix",
        memory_solver_for(mismatch(&bytes)),
    );

    // Changing subtraction by one to subtraction by two must trap on
    // a singleton. Replay the same ordinary input through both Wasms.
    let original = bytes.clone();
    let encoded = |n| {
        let mut code = vec![];
        Instruction::I64Const((n << 32) | 4i64).encode(&mut code);
        code
    };
    views::mutate_one(
        &mut bytes,
        |op| matches!(op, Operator::I64Const { value: 4294967300 }),
        &encoded(1i64),
        &encoded(2i64),
    );
    let solver = memory_solver_for(Bool::and(&[valid(&xs), n.eq(u32v(1)), mismatch(&bytes)]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    assert_eq!(fixed::try_replay(&original, input).unwrap(), input[0]);
    assert!(fixed::try_replay(&bytes, input).is_err());
}

#[test]
fn offset_byte_views_keep_their_actual_length_and_compare_both_operands() {
    let [a, b, n] = args().map(|x| x.extract(63, 32));
    let left = a.extract(7, 0).zero_ext(24);
    let right = b.extract(7, 0).zero_ext(24);
    let q = Bool::or(&[left.eq(u32v(b'q'.into())), left.eq(u32v(b'Q'.into()))]);
    let equal = Bool::and(&[n.eq(u32v(3)), q, right.eq(u32v(b'['.into()))]);
    let bad = Bool::or(&[n.bvult(u32v(1)), n.bvugt(u32v(3))]);
    expect_memory(
        "fold ASCII letters only, including a shorter and empty slice",
        "let row=[0u8,a as u8,b as u8];let piece=&row[1..n as usize];piece.eq_ignore_ascii_case(&[b'Q',b'['])",
        "bool",flag(equal,64),bad);
}

#[test]
fn calling_a_private_byte_classifier_keeps_the_callers_buffer_private() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        fn digit(x:u8)->bool{x.is_ascii_digit()}
        #[contract]pub fn run(a:u32,b:u32,n:u32)->bool reads {} {
            let row=[a as u8,b as u8];
            let part=&row[..n as usize];
            digit(part.last().copied().unwrap_or(0u8))
        }"#,
    );
    let xs = args();
    let n = xs[2].extract(63, 32);
    let byte = n
        .eq(u32v(1))
        .ite(&xs[0], &xs[1])
        .extract(39, 32)
        .zero_ext(24);
    let digit = Bool::and(&[n.ne(u32v(0)), byte.bvuge(u32v(48)), byte.bvule(u32v(57))]);
    let trap = Bool::or(&[valid(&xs).not(), n.bvugt(u32v(2))]);
    require_unsat(
        "private scalar leaf after checked last",
        memory_solver_for(inequivalence(
            Module::parse(&bytes).run("run", &xs),
            Outcome {
                word: flag(digit, 64),
                trap,
            },
        )),
    );
}
