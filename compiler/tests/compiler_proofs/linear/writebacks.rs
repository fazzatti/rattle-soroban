//! Use the emitted copy helper with arbitrary start and end positions.
//! The reference works on the two original values without a slice model.
use super::*;
use wasmparser::{Operator, Parser, Payload};

#[test]
fn saved_window_copies_preserve_endpoints_neighbors_and_previous_snapshots() {
    let wasm = artifact(include_str!("writebacks.rt"));
    let module = Module::parse(&wasm);
    let xs = args();
    let [x, y, width] = xs.each_ref().map(|v| v.extract(63, 32));
    let lo = width.extract(31, 16).zero_ext(16);
    let hi = width.extract(15, 0).zero_ext(16);
    let bad = Bool::or(&[valid(&xs).not(), lo.bvugt(&hi), hi.bvugt(u32v(2))]);
    let swap = Bool::and(&[lo.eq(u32v(0)), hi.eq(u32v(2))]);
    let left = swap.ite(&y, &x);
    let right = swap.ite(&x, &y);
    let reversed = left.bvadd(right.bvmul(u32v(3))).bvxor(&x);
    let reversed_bytes = left
        .extract(7, 0)
        .zero_ext(24)
        .bvadd(right.extract(7, 0).zero_ext(24).bvmul(u32v(256)));
    let kept = lo.eq(u32v(0)).ite(&y, &x);
    let nonempty = Bool::or(&[bad.clone(), lo.eq(&hi)]);
    let both = x.bvxor(&y);
    let mismatch = |m: &Module<'_>, name: &str, ret: &BV, trap: &Bool| {
        inequivalence(
            m.run(name, &xs),
            Outcome {
                word: ret.concat(u32v(4)),
                trap: trap.clone(),
            },
        )
    };
    for (name, answer, trap) in [
        ("run", reversed.clone(), bad.clone()),
        ("bytes", reversed_bytes, bad.clone()),
        ("set", kept.bvadd(u32v(7)).bvxor(&y), nonempty.clone()),
        ("update", both.bvxor(u32v(1)), nonempty),
        (
            "chunks",
            width.eq(u32v(1)).ite(&both, &both.bvxor(u32v(1))),
            Bool::or(&[valid(&xs).not(), width.eq(u32v(0))]),
        ),
    ] {
        require_unsat(
            &format!("{name} writes only the borrowed window"),
            memory_solver_for(mismatch(&module, name, &answer, &trap)),
        );
    }
    // Exactly one shared helper copies prefix, replacement and suffix.
    // Suppress the suffix copy but consume the same three operands.
    let mut ends = vec![];
    for item in Parser::new(0).parse_all(&wasm) {
        if let Payload::CodeSectionEntry(f) = item.unwrap() {
            let copies = f
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .map(Result::unwrap)
                .filter_map(|(op, at)| matches!(op, Operator::MemoryCopy { .. }).then_some(at))
                .collect::<Vec<_>>();
            if let [_, _, suffix] = copies[..] {
                ends.push(suffix);
            }
        }
    }
    assert_eq!(ends.len(), 1);
    let mut mutant = wasm.clone();
    let at = ends[0];
    assert_eq!(&wasm[at..at + 4], &[0xfc, 0x0a, 0, 0]);
    mutant[at..at + 4].copy_from_slice(&[0x1a, 0x1a, 0x1a, 1]);
    let counter = memory_solver_for(Bool::and(&[
        bad.not(),
        width.eq(u32v(1)),
        y.ne(u32v(0)),
        mismatch(&Module::parse(&mutant), "run", &reversed, &bad),
    ]));
    assert_eq!(counter.check(), SatResult::Sat);
    let model = counter.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|v| model.eval(v, true).unwrap().as_u64().unwrap() as i64);
    assert_ne!(
        fixed::try_replay(&wasm, input).unwrap(),
        fixed::try_replay(&mutant, input).unwrap()
    );
}

#[test]
fn packed_window_offsets_do_not_depend_on_the_aligned_source_address() {
    // In one Wasm page each owner has at most 8192 eight-byte words.
    // Quantify over the two endpoints, both low halves and every length
    // allowed by the arena, not just the two-element test fixture.
    let [base, patch, first, last] =
        ["base", "patch", "first", "last"].map(|name| BV::new_const(name, 64));
    let len = |v: &BV| v.extract(63, 32);
    let high = base.bvor(word(u32::MAX.into()));
    let prefix = first.bvadd(&patch);
    let a = len(&first).zero_ext(32);
    let b = len(&last).zero_ext(32);
    let n = len(&base).zero_ext(32);
    let k = len(&patch).zero_ext(32);
    let guard = Bool::or(&[high.bvult(&first), high.bvult(&last)]);
    let native = Bool::or(&[a.bvugt(&n), b.bvugt(&n)]);
    require_unsat(
        "inclusive endpoint checks use only the high halves",
        solver_for(guard.xor(&native)),
    );
    let assumed = Bool::and(&[
        valid(&[first, last]),
        n.bvule(word(8192)),
        k.bvule(&n),
        a.bvule(&b),
        b.bvule(&n),
        patch.extract(2, 0).eq(BV::from_u64(0, 3)),
    ]);
    let offset = len(&prefix).zero_ext(32);
    let total = offset.bvadd(n.bvsub(&b));
    let wrong = Bool::or(&[
        offset.ne(a.bvadd(&k)),
        total.bvugt(n.bvadd(&n)),
        Bool::and(&[k.eq(b.bvsub(&a)), Bool::or(&[total.ne(&n), offset.ne(&b)])]),
    ]);
    require_unsat(
        "copy offset, capacity and exact-width replacement",
        solver_for(Bool::and(&[assumed, wrong])),
    );
}
