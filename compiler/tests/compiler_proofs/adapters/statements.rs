//! Independently interpret emitted conditionals with no result words.
//! Inputs are arbitrary encoded values, including invalid tags.
use super::*;
use wasmparser::BlockType::Empty;

#[test]
fn statements_keep_guard_order_and_preserve_the_last_live_assignment() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub fn update(first:bool,a:u32,b:u32)->u32 reads {} {
            let mut answer=a;
            if first { answer=b; }
            if a<b { answer=7; }
            answer
        }"#,
    );
    let module = Module::parse(&bytes);
    let ops = body(&module, module.exports["update"]);
    // Exercise both paths: a Bool guard converted by i32.wrap_i64,
    // then a native i32 predicate. No unit fallback may survive.
    assert!(ops
        .windows(2)
        .any(|pair| matches!(pair, [(Op::I32WrapI64, _), (Op::If { blockty: Empty }, _)])));
    let at = unique(ops.windows(2).filter_map(|pair| match pair {
        [(Op::I64LtU, at), (Op::If { blockty: Empty }, _)] => Some(*at),
        _ => None,
    }));
    let xs = ["first", "a", "b"].map(|n| BV::new_const(n, 64));
    let [first, a, b] = &xs;
    let valid = Bool::and(&[
        first.bvule(word(1)),
        a.extract(31, 0).eq(u32v(4)),
        b.extract(31, 0).eq(u32v(4)),
    ]);
    let expected = a
        .extract(63, 32)
        .bvult(b.extract(63, 32))
        .ite(&word((7 << 32) | 4), &first.eq(word(1)).ite(b, a));
    let wrong = |module: &Module<'_>| {
        inequivalence(
            module.run("update", &xs),
            Outcome {
                word: expected.clone(),
                trap: valid.not(),
            },
        )
    };
    unsat("overlapping one-arm updates", wrong(&module));
    // Substituting <= for < keeps the module valid but writes 7 on
    // a tie. Require a valid distinguishing input and replay both.
    let mut changed = bytes.clone();
    assert_eq!(changed[at], 0x54);
    changed[at] = 0x58;
    let sample = witness(wrong(&Module::parse(&changed)), valid.clone(), &xs);
    assert_eq!(sample[1], sample[2]);
    assert_ne!(sample[1], (7 << 32) | 4);
    assert_eq!(replay(&bytes, "update", &sample), sample[1]);
    assert_eq!(replay(&changed, "update", &sample), (7 << 32) | 4);
}

#[test]
fn a_fallible_update_is_not_speculated_or_elided() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub fn increment(enabled:bool,a:u32)->u32 reads {} {
            let mut answer=a;
            if enabled { answer=a+1; }
            answer
        }"#,
    );
    let module = Module::parse(&bytes);
    let ops = body(&module, module.exports["increment"]);
    assert!(ops
        .windows(2)
        .any(|pair| matches!(pair, [(Op::I32WrapI64, _), (Op::If { blockty: Empty }, _)])));
    let xs = ["enabled", "a"].map(|n| BV::new_const(n, 64));
    let [flag, a] = &xs;
    let n = a.extract(63, 32);
    let guard = flag.eq(word(1));
    let expected = Outcome {
        word: guard.ite(&n.bvadd(u32v(1)).concat(u32v(4)), a),
        trap: Bool::or(&[
            flag.bvugt(word(1)),
            a.extract(31, 0).ne(u32v(4)),
            Bool::and(&[guard, n.eq(u32v(u32::MAX))]),
        ]),
    };
    unsat(
        "checked addition only on the selected path",
        inequivalence(module.run("increment", &xs), expected),
    );
}
