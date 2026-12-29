//! Execute the emitted local instructions with arbitrary incoming words.
//! A mutation redirects only one arm to a same-typed but different value.
use super::*;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub struct Snapshot;
#[contractimpl] impl Snapshot {
    pub fn repeated(flag:bool,a:u32,b:u32)->u32 reads {} {
        let first = a;
        let copy = first;
        if flag { copy } else { first }
    }
    pub fn joined(flag:bool,a:u32,b:u32)->u32 reads {} {
        let value = if flag { a } else { b };
        let first = value;
        let copy = first;
        if flag { first } else { copy }
    }
    pub fn change_source(flag:bool,mut a:u32,b:u32)->u32 reads {} {
        let before = a;
        if flag { a = b; }
        before.wrapping_sub(a)
    }
    pub fn change_copy(flag:bool,a:u32,b:u32)->u32 reads {} {
        let mut after = a;
        if flag { after = b; }
        after.wrapping_sub(a)
    }
    pub fn divide(flag:bool,a:u32,b:u32)->u32 reads {} {
        let quotient = a / b;
        let saved = quotient;
        if flag { saved } else { b }
    }
    pub fn looped(flag:bool,a:u32,b:u32)->u32 reads {} {
        let stable = a;
        let mut current = b;
        let mut i = 0u32;
        #[bounded(3)] while i < 3u32 {
            let previous = current;
            current = current.wrapping_add(stable);
            if flag { current = current ^ previous; }
            i += 1;
        }
        current
    }
}"#;

fn inputs() -> ([BV; 3], Bool) {
    let xs = ["flag", "a", "b"].map(|id| BV::new_const(id, 64));
    let valid = Bool::and(&[
        xs[0].bvule(word(1)),
        xs[1].extract(31, 0).eq(u32v(4)),
        xs[2].extract(31, 0).eq(u32v(4)),
    ]);
    (xs, valid)
}

#[test]
fn both_copy_reads_use_the_same_checked_word_in_their_original_arms() {
    let bytes = artifact(SOURCE);
    let module = Module::parse(&bytes);
    let (xs, valid) = inputs();
    let wrong = |m: &Module<'_>| {
        inequivalence(
            m.run("repeated", &xs),
            Outcome {
                word: xs[1].clone(),
                trap: valid.not(),
            },
        )
    };
    unsat("both arms receive a even when b differs", wrong(&module));

    let ops = body(&module, module.exports["repeated"]);
    let at = unique(ops.windows(5).filter_map(|window| match window {
        [
            (Op::If { .. }, _),
            (Op::LocalGet { local_index: 1 }, at),
            (Op::Else, _),
            (Op::LocalGet { local_index: 1 }, _),
            (Op::End, _),
        ] => Some(*at),
        _ => None,
    }));
    let mutant = retarget(&bytes, at, 0x20, 1, 2);
    let sample = witness(wrong(&Module::parse(&mutant)), valid, &xs);
    assert_eq!(sample[0], 1);
    assert_ne!(sample[1], sample[2]);
    assert_eq!(replay(&bytes, "repeated", &sample), sample[1]);
    assert_eq!(replay(&mutant, "repeated", &sample), sample[2]);
}

#[test]
fn branch_writes_trapping_sources_and_back_edges_preserve_snapshots() {
    let bytes = artifact(SOURCE);
    let module = Module::parse(&bytes);
    let (xs, valid) = inputs();
    let flag = xs[0].eq(word(1));
    let a = xs[1].extract(63, 32);
    let b = xs[2].extract(63, 32);
    let check = |name: &str, answer: BV, trap: Bool| {
        unsat(
            name,
            inequivalence(
                module.run(name, &xs),
                Outcome {
                    word: answer.concat(u32v(4)),
                    trap: Bool::or(&[valid.not(), trap]),
                },
            ),
        );
    };
    check("joined", flag.ite(&a, &b), Bool::from_bool(false));
    check(
        "change_source",
        flag.ite(&a.bvsub(&b), &u32v(0)),
        Bool::from_bool(false),
    );
    check(
        "change_copy",
        flag.ite(&b.bvsub(&a), &u32v(0)),
        Bool::from_bool(false),
    );
    // Division must run before the condition, even if the false arm
    // ignores its value. The zero divisor remains a trap on both paths.
    let quotient = quotient(&a, &b);
    check("divide", flag.ite(&quotient, &b), b.eq(u32v(0)));

    assert!(body(&module, module.exports["looped"])
        .iter()
        .any(|(op, _)| matches!(op, Op::Loop { .. })));
    let mut expected = b;
    for _ in 0..3 {
        let sum = expected.bvadd(&a);
        expected = flag.ite(&sum.bvxor(&expected), &sum);
    }
    check("looped", expected, Bool::from_bool(false));
}
