//! The independent instruction reader sees neither proof rules nor the
//! compiler's typed transition model. Check the emitted SDK error word,
//! argument validation, precedence and the exact positive-path word.
use super::*;

const ERRORS: &str = r#"#![dialect(Rust)]
#![soroban]
#[contracterror] #[derive(Copy,Clone)] #[repr(u32)]
pub enum Problem { First = 103, Second = 102 }
#[contract] pub struct Record;
#[contractimpl] impl Record {
    pub fn run(env: Env, first: u32, second: u32) -> u32
        requires { first > 0 && second > 0 }
        rejects {
            first == 0 => Problem::First,
            first > 0 && second == 0 => Problem::Second
        }
        cover { first > 1 && second == 1 }
        ensures { result == first }
    {
        assert_with_error!(&env, first > 0, Problem::First);
        assert_with_error!(&env, second > 0, Problem::Second);
        first
    }
}"#;

fn mismatch(bytes: &[u8], memory: bool) -> Bool {
    let a = BV::new_const("first", 64);
    let b = BV::new_const("second", 64);
    let trap = Bool::or(&[a.extract(31, 0).ne(u32v(4)), b.extract(31, 0).ne(u32v(4))]);
    let first = u32v(103).concat(u32v(3));
    let second = u32v(102).concat(u32v(3));
    let output = a
        .extract(63, 32)
        .eq(u32v(0))
        .ite(&first, &b.extract(63, 32).eq(u32v(0)).ite(&second, &a));
    let actual = (if memory {
        Module::scalar(bytes)
    } else {
        Module::parse(bytes)
    })
    .run("run", &[a, b]);
    inequivalence(actual, Outcome { word: output, trap })
}

#[test]
fn the_first_discriminant_survives_both_optimization_goals() {
    let reversed=ERRORS.replace(
        "assert_with_error!(&env, first > 0, Problem::First);\n        assert_with_error!(&env, second > 0, Problem::Second);",
        "assert_with_error!(&env, second > 0, Problem::Second);\n        assert_with_error!(&env, first > 0, Problem::First);");
    for (memory, emit) in [
        (false, artifact as fn(&str) -> Vec<u8>),
        (true, memory_artifact),
    ] {
        unsat("guard priority", mismatch(&emit(ERRORS), memory));
        assert_eq!(
            solver_for(mismatch(&emit(&reversed), memory)).check(),
            SatResult::Sat
        );
    }
}

#[test]
fn deadlines_are_inclusive_at_every_ledger_and_zero_afterwards() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn run(ledger:u32,deadline:u32,amount:u32)->u32
    cover {ledger == deadline && amount > 0}
    cover {ledger > deadline}
    ensures {result == (if ledger <= deadline {amount} else {0})}
    {if ledger > deadline {0} else {amount}}"#;
    let current = BV::new_const("ledger", 64);
    let deadline = BV::new_const("deadline", 64);
    let amount = BV::new_const("amount", 64);
    let args = [current.clone(), deadline.clone(), amount.clone()];
    let invalid = Bool::or(&args.each_ref().map(|word| word.extract(31, 0).ne(u32v(4))));
    let expected = current
        .extract(63, 32)
        .bvule(deadline.extract(63, 32))
        .ite(&amount, &word(4));
    for (memory, emit) in [
        (false, artifact as fn(&str) -> Vec<u8>),
        (true, memory_artifact),
    ] {
        let check = |text: &str| {
            inequivalence(
                if memory {
                    Module::scalar(&emit(text)).run("run", &args)
                } else {
                    Module::parse(&emit(text)).run("run", &args)
                },
                Outcome {
                    word: expected.clone(),
                    trap: invalid.clone(),
                },
            )
        };
        unsat("inclusive deadline", check(source));
        assert_eq!(
            solver_for(check(
                &source.replace("{if ledger > deadline", "{if ledger >= deadline")
            ))
            .check(),
            SatResult::Sat
        );
    }
}
