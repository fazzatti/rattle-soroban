//! Exact byte and word observations through each live writeback path.
//! Host replies are independent. No equality of opaque handles or
//! successful allocation is assumed.
use super::*;

fn num(n: u32) -> BV {
    u32v(n).concat(u32v(4))
}

#[test]
fn overlapping_move_has_a_fresh_snapshot_before_the_sdk_exit() {
    let bytes = compile(
        "e:Env,a:u32,b:u32,n:u32",
        "Vec<u32>",
        "let mut row=[a,b,7u32,11u32]; let old=row;
         row.copy_within(1..3,n as usize);
         let result=[row[0],row[1],row[2],row[3],old[0],old[1],old[2],old[3]];
         Vec::from_array(&e,result)",
    );
    let [a, b, n] = args();
    let old = [a.clone(), b.clone(), num(7), num(11)];
    let host = reply("snapshot");
    let mismatch = |bytes: &[u8], at: usize| {
        let module = Module::with_imports(bytes, &[("v", "g", 2)]);
        let xs = [a.clone(), b.clone(), num(at as u32)];
        let mut expected = old.to_vec();
        // Read from the immutable original even when the two ranges overlap.
        expected[at..at + 2].clone_from_slice(&old[1..3]);
        expected.extend_from_slice(&old);
        let (out, events) = module.scripted("run", &xs, std::slice::from_ref(&host));
        Bool::or(&[
            disagreement(&events[0], &valid(&xs), &expected),
            inequivalence(
                out,
                Outcome {
                    word: host.word.clone(),
                    trap: Bool::or(&[valid(&xs).not(), host.trap.clone()]),
                },
            ),
        ])
    };
    for at in 0..=2 {
        require_unsat(
            &format!("overlap at {at} and stable original row"),
            memory_solver_for(mismatch(&bytes, at)),
        );
    }
    // All other raw n words, including every bad tag, must trap before
    // crossing the SDK boundary. A disabled host site has no effect.
    let module = Module::with_imports(&bytes, &[("v", "g", 2)]);
    let others = Bool::and(&[n.ne(num(0)), n.ne(num(1)), n.ne(num(2))]);
    let (out, events) = module.scripted(
        "run",
        &[a.clone(), b.clone(), n],
        std::slice::from_ref(&host),
    );
    unsat(
        "no export after a rejected offset",
        Bool::and(&[
            others,
            Bool::or(&[out.trap.not(), events[0].enabled.clone()]),
        ]),
    );

    // The final append reserves two four-word capacities at byte 96.
    // Redirect only its destination over the first snapshot. Its
    // length and the host pointer for the result remain unchanged.
    let mut bad = bytes.clone();
    let ptr = (8_i64 << 32) | 96;
    let mut before = vec![];
    let mut after = vec![];
    Instruction::I64Const(ptr).encode(&mut before);
    Instruction::I64Const(8_i64 << 32).encode(&mut after);
    views::mutate_one(
        &mut bad,
        |op| matches!(op,Operator::I64Const{value} if *value==ptr),
        &before,
        &after,
    );
    let solver = memory_solver_for(Bool::and(&[
        valid(&old),
        a.ne(&b),
        host.trap.not(),
        mismatch(&bad, 0),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
}

#[test]
fn byte_handle_trace_respects_both_edges_and_every_individual_failure() {
    let bytes = compile(
        "e:Env,input:BytesN<3>,to:u32",
        "Bytes",
        "let mut row=input.to_array(); row.copy_within(0..1,to as usize);
         Bytes::from_slice(&e,&row)",
    );
    let module = Module::with_imports(&bytes, &[("b", "8", 1), ("b", "f", 3), ("b", "e", 2)]);
    let [input, to, _] = args();
    // Validate the input width. Offset zero directly selects the source
    // slice. Otherwise the prefix is sliced before the source. Only a
    // nonempty suffix can issue the final slice and append.
    let mut id = 0;
    let replies = [0, 1, 1, 1, 2, 1, 2].map(|import| {
        id += 1;
        Reply {
            import,
            word: BV::new_const(format!("reply_{id}"), 64),
            trap: Bool::new_const(format!("fail_{id}")),
        }
    });
    let (out, events) = module.scripted("run", &[input.clone(), to.clone()], &replies);
    let byte_handle = |v: &BV| v.extract(31, 0).eq(u32v(72));
    let mut differences = vec![];
    let mut call = |i: usize, live: Bool, expected: &[BV]| {
        let event = &events[i];
        assert_eq!(event.args.len(), expected.len());
        differences.push(live.xor(&event.enabled));
        for (value, arg) in event.args.iter().zip(expected) {
            differences.push(Bool::and(&[live.clone(), value.ne(arg)]));
        }
        Bool::and(&[live, replies[i].trap.not()])
    };
    let checked = call(0, byte_handle(&input), std::slice::from_ref(&input));
    let pos = to.extract(63, 32);
    let active = Bool::and(&[
        checked,
        replies[0].word.eq(num(3)),
        to.extract(31, 0).eq(u32v(4)),
        pos.bvule(u32v(2)),
    ]);
    let first = to.eq(num(0));
    let last = to.eq(num(2));
    let source = [input.clone(), num(0), num(1)];
    let direct = call(1, Bool::and(&[active.clone(), first.clone()]), &source);
    let head = call(
        2,
        Bool::and(&[active, first.not()]),
        &[input.clone(), num(0), to],
    );
    let copy = call(3, head, &source);
    let joined = call(4, copy, &[replies[2].word.clone(), replies[3].word.clone()]);
    let ready = Bool::or(&[direct, joined]);
    let prefix = first.ite(&replies[1].word, &replies[4].word);
    let end = pos.bvadd(u32v(1)).concat(u32v(4));
    let tail = call(
        5,
        Bool::and(&[ready.clone(), last.not()]),
        &[input, end, num(3)],
    );
    let merged = call(6, tail, &[prefix.clone(), replies[5].word.clone()]);
    let result = last.ite(&prefix, &replies[6].word);
    let done = Bool::or(&[Bool::and(&[ready, last]), merged]);
    let trap = Bool::or(&[done.not(), byte_handle(&result).not()]);
    differences.push(inequivalence(out, Outcome { word: result, trap }));
    unsat(
        "slice replacement byte handle, call order and traps",
        Bool::or(&differences),
    );
}
