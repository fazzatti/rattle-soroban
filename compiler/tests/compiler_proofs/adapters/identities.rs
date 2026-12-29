//! Decode and execute identity copies and real tag checks together.
use super::*;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Env,Val,IntoVal,FromVal};
#[contract] pub struct Words;
#[contractimpl] impl Words {
    pub fn choose(e:Env,first:bool,n:u32,other:Val)->Val reads {} {
        let raw:Val=n.into_val(&e);
        if first {raw} else {other}
    }
    pub fn snapshot(e:Env,change:bool,mut n:u32,m:u32)->Val reads {} {
        let raw:Val=n.into_val(&e);
        if change {n=m;}
        if n==m {raw} else {m.into_val(&e)}
    }
    pub fn ignored(e:Env,n:u32,other:Val)->Val reads {} {
        let unused:Val=n.into_val(&e);
        other
    }
    pub fn checked(e:Env,raw:Val,other:u32)->u32 reads {} {
        let unused:u32=FromVal::from_val(&e,&raw);
        other
    }
}"#;

fn u32_tag(n: &BV) -> Bool {
    n.extract(31, 0).eq(u32v(4))
}

#[test]
fn erased_identity_writebacks_preserve_the_chosen_word_and_wire_validation() {
    let bytes = artifact(SOURCE);
    let module = Module::parse(&bytes);
    let ops = body(&module, module.exports["choose"]);
    // The original bool and u32 validators may keep their writes.
    // No raw Val writeback or fourth scratch slot should survive.
    assert!(!ops.iter().any(|(op, _)| matches!(
        op,
        Op::LocalSet { local_index: 2.. }
            | Op::LocalTee { local_index: 2.. }
            | Op::LocalGet { local_index: 3.. }
    )));
    let args = ["select", "number", "other"].map(|id| BV::new_const(id, 64));
    let [first, n, other] = &args;
    let valid = Bool::and(&[first.bvule(word(1)), u32_tag(n)]);
    let wrong = |m: &Module<'_>| {
        inequivalence(
            m.run("choose", &args),
            Outcome {
                word: first.eq(word(1)).ite(n, other),
                trap: valid.not(),
            },
        )
    };
    unsat("Val copy through SDK IntoVal", wrong(&module));

    let at = unique(ops.windows(3).filter_map(|s| match s {
        [(Op::If { .. }, _), (Op::LocalGet { local_index: 1 }, at), (Op::Else, _)] => Some(*at),
        _ => None,
    }));
    let mutant = retarget(&bytes, at, 0x20, 1, 2);
    let witness = witness(wrong(&Module::parse(&mutant)), valid, &args);
    assert_eq!(witness[0], 1);
    assert_ne!(witness[1], witness[2]);
    assert_eq!(replay(&bytes, "choose", &witness), witness[1]);
    assert_eq!(replay(&mutant, "choose", &witness), witness[2]);
}

#[test]
fn overwritten_sources_and_unused_decoders_preserve_snapshots_and_traps() {
    let bytes = artifact(SOURCE);
    let m = Module::parse(&bytes);
    let args = ["change", "x", "y"].map(|id| BV::new_const(id, 64));
    let [flag, x, y] = &args;
    // Changing n makes the condition true but must not alter raw.
    let return_original = Bool::or(&[flag.eq(word(1)), x.eq(y)]);
    unsat(
        "mutable source still returns snapshot",
        inequivalence(
            m.run("snapshot", &args),
            Outcome {
                word: return_original.ite(x, y),
                trap: Bool::or(&[flag.bvugt(word(1)), u32_tag(x).not(), u32_tag(y).not()]),
            },
        ),
    );
    for (name, valid) in [
        ("ignored", u32_tag(x)),
        ("checked", Bool::and(&[u32_tag(x), u32_tag(y)])),
    ] {
        unsat(
            name,
            inequivalence(
                m.run(name, &args[1..]),
                Outcome {
                    word: y.clone(),
                    trap: valid.not(),
                },
            ),
        );
    }
}
