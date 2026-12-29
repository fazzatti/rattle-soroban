//! Independent proofs on the final physical slots, including shared
//! bodies whose logical local numbering differs at source level.
use super::*;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
#[contract]pub struct Frames;
#[contractimpl]impl Frames{
    pub fn reuse(flag:bool,a:u32,b:u32)->u32 reads {} {
        let first=if flag{a}else{b};
        let later=if flag{first ^ b}else{first | a};
        if flag{later}else{later ^ b}
    }
    pub fn shifted(flag:bool,a:u32,b:u32)->u32 reads {} {
        let discarded=41u32;
        let first=if flag{a}else{b};
        let later=if flag{first ^ b}else{first | a};
        if flag{later}else{later ^ b}
    }
    pub fn no_frame(flag:bool,a:u32,b:u32)->u32 reads {} {
        let discarded=17u32;
        let forwarded=a;
        if flag{forwarded}else{b}
    }
    pub fn carried(flag:bool,a:u32,b:u32)->u32 reads {} {
        let discarded=13u32;
        let snapshot=if flag{a}else{b};
        let mut value=snapshot;
        let mut i=0u32;
        #[bounded(3)] while i<3u32 {
            let previous=value;
            value=value.wrapping_add(i);
            if flag{value=value ^ previous;}
            i+=1;
        }
        value ^ snapshot
    }
    pub fn failed(flag:bool,a:u32,b:u32)->u32 reads {} {
        let discarded=7u32;
        let before=if flag{a}else{b};
        let after=before / b;
        if flag{after}else{a}
    }
}"#;

fn frame(module: &Module<'_>, name: &str) -> u32 {
    module.functions[module.exports[name] - module.imports.len()]
        .1
        .get_locals_reader()
        .unwrap()
        .into_iter()
        .map(|decl| decl.unwrap().0)
        .sum()
}

fn inputs() -> ([BV; 3], Bool) {
    let args = ["choice", "a", "b"].map(|name| BV::new_const(name, 64));
    let valid = Bool::and(&[
        args[0].bvule(word(1)),
        args[1].extract(31, 0).eq(u32v(4)),
        args[2].extract(31, 0).eq(u32v(4)),
    ]);
    (args, valid)
}

#[test]
fn both_outer_assignments_share_one_slot_with_a_live_counterexample() {
    let bytes = artifact(SOURCE);
    let module = Module::parse(&bytes);
    assert_eq!(frame(&module, "reuse"), 1);
    assert_eq!(module.exports["reuse"], module.exports["shifted"]);
    let ops = body(&module, module.exports["reuse"]);
    assert_eq!(
        ops.iter()
            .filter(|(op, _)| matches!(
                op,
                Op::LocalSet { local_index: 3 } | Op::LocalTee { local_index: 3 }
            ))
            .count(),
        2
    );
    let (args, valid) = inputs();
    let a = args[1].extract(63, 32);
    let b = args[2].extract(63, 32);
    let expected = args[0].eq(word(1)).ite(&a.bvxor(&b), &b.bvor(&a).bvxor(&b));
    let wrong = |m: &Module<'_>, name: &str| {
        inequivalence(
            m.run(name, &args),
            Outcome {
                word: expected.concat(u32v(4)),
                trap: valid.not(),
            },
        )
    };
    for name in ["reuse", "shifted"] {
        unsat(name, wrong(&module, name));
    }
    // Read a live parameter in place of the last use of the joined value.
    let at = ops
        .iter()
        .rev()
        .find_map(|(op, at)| matches!(op, Op::LocalGet { local_index: 3 }).then_some(*at))
        .unwrap();
    let mutant = retarget(&bytes, at, 0x20, 3, 1);
    let sample = witness(wrong(&Module::parse(&mutant), "reuse"), valid, &args);
    assert_eq!(sample[0], 0);
    let a = (sample[1] >> 32) as u32;
    let b = (sample[2] >> 32) as u32;
    let tag = |v: u32| (u64::from(v) << 32) | 4;
    let correct = tag((b | a) ^ b);
    let changed = tag(a ^ b);
    assert_ne!(correct, changed);
    assert_eq!(replay(&bytes, "reuse", &sample), correct);
    assert_eq!(replay(&mutant, "reuse", &sample), changed);
}

#[test]
fn zero_locals_backedges_and_trapping_definitions_preserve_wire_behavior() {
    let bytes = artifact(SOURCE);
    let module = Module::parse(&bytes);
    let (args, valid) = inputs();
    let choose = args[0].eq(word(1));
    let a = args[1].extract(63, 32);
    let b = args[2].extract(63, 32);
    let check = |name: &str, value: &BV, trap: Bool| {
        unsat(
            name,
            inequivalence(
                module.run(name, &args),
                Outcome {
                    word: value.concat(u32v(4)),
                    trap: Bool::or(&[valid.not(), trap]),
                },
            ),
        )
    };
    let snapshot = choose.ite(&a, &b);
    assert_eq!(frame(&module, "no_frame"), 0);
    check("no_frame", &snapshot, Bool::from_bool(false));
    assert!(body(&module, module.exports["carried"])
        .iter()
        .any(|(op, _)| matches!(op, Op::Loop { .. })));
    let mut value = snapshot.clone();
    for i in 0..3 {
        let next = value.bvadd(u32v(i));
        value = choose.ite(&next.bvxor(&value), &next);
    }
    check("carried", &value.bvxor(&snapshot), Bool::from_bool(false));
    // Division precedes the branch that might ignore it.
    // Split the Boolean domain before bit-blasting the division.
    // On the third path every other 64-bit flag must fail validation.
    let [f, x, y] = args;
    let malformed = module.run("failed", &[f.clone(), x.clone(), y.clone()]);
    unsat(
        "invalid choice",
        Bool::and(&[f.bvugt(word(1)), malformed.trap.not()]),
    );
    for (flag, expected) in [(0, a.clone()), (1, quotient(&a, &b))] {
        let trap = Bool::or(&[
            x.extract(31, 0).ne(u32v(4)),
            y.extract(31, 0).ne(u32v(4)),
            b.eq(u32v(0)),
        ]);
        unsat(
            &format!("eager divide on path {flag}"),
            inequivalence(
                module.run("failed", &[word(flag), x.clone(), y.clone()]),
                Outcome {
                    word: expected.concat(u32v(4)),
                    trap,
                },
            ),
        );
    }
}
