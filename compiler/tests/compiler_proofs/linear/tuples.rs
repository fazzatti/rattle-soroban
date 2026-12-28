//! A local conditional product must retain both lanes without consulting
//! a host vector. Compare the Wasm to scalar reference expressions on all
//! three raw inputs, including invalid tags and failing prefix bounds.
use super::*;
use wasmparser::Operator;

#[test]
fn conditional_pair_keeps_source_order_and_does_not_skip_prefix_checks() {
    let bytes = kernel(
        "u32",
        "let row=[a,b]; let prefix=&row[..n as usize];
         let (left,right)=if n==2 {(a,prefix[1])} else {(b,a)};
         left.wrapping_sub(right)",
    );
    let xs = args();
    let [a, b, n] = xs.each_ref().map(|x| x.extract(63, 32));
    let answer = n
        .eq(u32v(2))
        .ite(&a.bvsub(&b), &b.bvsub(&a))
        .concat(u32v(4));
    let trap = Bool::or(&[valid(&xs).not(), n.bvugt(u32v(2))]);
    require_unsat(
        "private product lanes and exact prefix bound",
        memory_solver_for(inequivalence(
            Module::parse(&bytes).run("run", &xs),
            Outcome {
                word: answer.clone(),
                trap: trap.clone(),
            },
        )),
    );

    // Read the first lane in place of the second. This remains a valid
    // tagged u32, but turns the nonzero difference into zero.
    let mut changed = bytes.clone();
    views::mutate_one(
        &mut changed,
        |op| matches!(op,Operator::I64Load{memarg} if memarg.offset==8),
        &[0x29, 3, 8],
        &[0x29, 3, 0],
    );
    let bad = Module::parse(&changed).run("run", &xs);
    let solver = memory_solver_for(Bool::and(&[
        trap.not(),
        n.eq(u32v(2)),
        bad.trap.not(),
        bad.word.eq(word(4)),
        bad.word.ne(&answer),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let evaluate = |x: &BV| model.eval(x, true).unwrap().as_u64().unwrap() as i64;
    let input = xs.each_ref().map(evaluate);
    assert_eq!(fixed::try_replay(&bytes, input).unwrap(), evaluate(&answer));
    assert_eq!(fixed::try_replay(&changed, input).unwrap(), 4);
}

#[test]
fn exhaustive_pair_match_distinguishes_success_and_both_insertion_points() {
    let xs = args();
    let [a, b, n] = xs.each_ref().map(|x| x.extract(63, 32));
    let nonempty = n.eq(u32v(1));
    let hit = Bool::and(&[nonempty.clone(), a.eq(&b)]);
    let after = Bool::and(&[nonempty, a.bvult(&b)]);
    let answer = hit.ite(&u32v(2), &flag(after, 32)).concat(u32v(4));
    let bytes = kernel(
        "u32",
        "let row=[a]; let prefix=&row[..n as usize];
         let (found,index)=match prefix.binary_search(&b) {
             Ok(i)=>(true,i as u32), Err(i)=>(false,i as u32)
         };
         if found {2} else {index}",
    );
    require_unsat(
        "private match status, insertion index and empty prefix",
        memory_solver_for(inequivalence(
            Module::parse(&bytes).run("run", &xs),
            Outcome {
                word: answer,
                trap: Bool::or(&[valid(&xs).not(), n.bvugt(u32v(1))]),
            },
        )),
    );
}

#[test]
fn nested_pair_selects_the_last_live_word_and_checks_the_bound_before_dispatch() {
    let bytes = kernel(
        "u32",
        "let row=[a,b]; let prefix=&row[..n as usize];
         let (found,last)=if n==2 {(true,prefix[1])}
             else if n==1 {(true,prefix[0])} else {(false,0u32)};
         if found {last} else {b.wrapping_sub(a)}",
    );
    let xs = args();
    let [a, b, n] = xs.each_ref().map(|x| x.extract(63, 32));
    // The empty prefix does not read the array. Longer prefixes keep
    // exactly the requested word, even when it is zero.
    let last = n.eq(u32v(1)).ite(&a, &b);
    let expected = n.eq(u32v(0)).ite(&b.bvsub(&a), &last);
    require_unsat(
        "nested pair, absent lane and prefix bounds before dispatch",
        memory_solver_for(inequivalence(
            Module::parse(&bytes).run("run", &xs),
            Outcome {
                word: expected.concat(u32v(4)),
                trap: Bool::or(&[valid(&xs).not(), n.bvugt(u32v(2))]),
            },
        )),
    );
}

#[test]
fn split_head_and_remaining_length_can_feed_the_callback_without_a_second_record() {
    let bytes = kernel(
        "u32",
        r#"let row=[a,b]; let prefix=&row[..n as usize];
        prefix.split_first().map(|(x,tail)| (*x).wrapping_sub(tail.len() as u32)).unwrap_or(b)"#,
    );
    let xs = args();
    let [a, b, n] = &xs;
    let end = n.extract(63, 32);
    let answer = end.eq(u32v(0)).ite(
        b,
        &a.extract(63, 32).bvsub(end.bvsub(u32v(1))).concat(u32v(4)),
    );
    let mismatch = |wasm: &[u8]| {
        inequivalence(
            Module::parse(wasm).run("run", &xs),
            Outcome {
                word: answer.clone(),
                trap: Bool::or(&[valid(&xs).not(), end.bvugt(u32v(2))]),
            },
        )
    };
    require_unsat(
        "private split with a checked prefix and both live fields",
        memory_solver_for(mismatch(&bytes)),
    );
    for section in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::CodeSectionEntry(body) = section.unwrap() {
            for op in body.get_operators_reader().unwrap() {
                assert!(!matches!(op.unwrap(),Operator::I64Load{memarg} if memarg.offset==8));
            }
        }
    }
    // The original two elements must still be stored independently.
    let mut wrong = bytes.clone();
    views::mutate_one(
        &mut wrong,
        |op| matches!(op,Operator::I64Store{memarg} if memarg.offset==8),
        &[0x37, 3, 8],
        &[0x37, 3, 0],
    );
    let solver = memory_solver_for(Bool::and(&[valid(&xs), end.eq(u32v(2)), mismatch(&wrong)]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let witness = xs
        .each_ref()
        .map(|v| model.eval(v, true).unwrap().as_u64().unwrap() as i64);
    assert_ne!(
        fixed::try_replay(&bytes, witness).unwrap(),
        fixed::try_replay(&wrong, witness).unwrap()
    );
}
