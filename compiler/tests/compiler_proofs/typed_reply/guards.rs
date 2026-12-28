//! Decode every argument word, even malformed ones. The contract entry
//! adapter must reject an invalid word before an unused argument can be
//! discarded. These checks stop at the Wasm return, before host rollback.
use super::*;

fn kernel(ty: &str, output: &str, expression: &str) -> Vec<u8> {
    artifact(&format!(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract, contractimpl, contracterror, contracttype, Error, Val}};
        #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)]
        pub enum Fault {{ Expired = 3, High = 4294967295 }}
        #[contracttype] #[derive(Copy,Clone,Debug)] #[repr(u32)]
        pub enum Mode {{ First = 3, Last = 4294967295 }}
        #[contract] pub struct Guard;
        #[contractimpl] impl Guard {{
            pub fn run(x: {ty}) -> {output} reads {{}} {{ {expression} }}
        }}"#
    ))
}

fn operators(bytes: &[u8]) -> Vec<(Operator<'_>, usize)> {
    let mut ops = vec![];
    for part in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = part.unwrap() {
            ops.extend(
                body.get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                    .map(Result::unwrap),
            );
        }
    }
    ops
}

#[test]
fn unrestricted_wire_inputs_need_no_conditional_or_helper() {
    let x = BV::new_const("forwarded_word", 64);
    for ty in ["Option<Val>", "Result<Val,Error>"] {
        let bytes = kernel(ty, ty, "x");
        prove(ty, &bytes, std::slice::from_ref(&x), total(x.clone()));
        let ops = operators(&bytes);
        assert!(
            matches!(
                ops.as_slice(),
                [
                    (Operator::LocalGet { local_index: 0 }, _),
                    (Operator::End, _)
                ]
            ),
            "{ty}: {ops:?}"
        );
    }
    for ty in ["Result<Option<Val>,Error>", "Option<Result<Val,Error>>"] {
        let bytes = kernel(ty, "bool", "true");
        prove(ty, &bytes, std::slice::from_ref(&x), total(word(1)));
        assert!(
            !operators(&bytes)
                .iter()
                .any(|(op, _)| matches!(op, Operator::If { .. } | Operator::Call { .. })),
            "{ty}"
        );
    }
}

fn known(x: &BV, tag: u32) -> Bool {
    Bool::or(&[3, u32::MAX].map(|n| x.eq(u32v(n).concat(u32v(tag)))))
}

#[test]
fn success_payloads_enum_codes_and_standalone_errors_still_check_their_words() {
    let x = BV::new_const("checked_word", 64);
    let error = x.extract(7, 0).eq(BV::from_u64(3, 8));
    let number = x.extract(31, 0).eq(u32v(4));
    let declared = known(&x, 3);
    for (ty, valid) in [
        ("Error", error.clone()),
        ("Mode", known(&x, 4)),
        ("Option<u32>", Bool::or(&[x.eq(word(2)), number.clone()])),
        (
            "Result<u32,Error>",
            Bool::or(&[error.clone(), number.clone()]),
        ),
        ("Result<u32,Fault>", Bool::or(&[declared.clone(), number])),
        ("Result<Val,Fault>", error.implies(&declared)),
        ("Result<Option<Val>,Fault>", error.implies(&declared)),
        ("Option<Result<Val,Fault>>", error.implies(&declared)),
    ] {
        prove(
            ty,
            &kernel(ty, "bool", "true"),
            std::slice::from_ref(&x),
            Outcome {
                word: word(1),
                trap: valid.not(),
            },
        );
    }
}

#[test]
fn flipping_the_error_branch_or_joining_mismatches_with_or_has_a_witness() {
    let x = BV::new_const("guard_mutant", 64);
    // Reverse the SDK Error test, then independently replace the one
    // conjunction of full-word comparisons between declared codes.
    for (ty, before, after, witness) in [
        ("Result<u32,Error>", 0x52, 0x51, (8 << 8) | 3),
        ("Result<Val,Fault>", 0x71, 0x72, DECLARED),
    ] {
        let original = kernel(ty, "bool", "true");
        // Exactly one side of each Result requires a check. Neither
        // validator should need a branch for the unrestricted side.
        let ops = operators(&original);
        assert!(
            !ops.iter().any(|(op, _)| matches!(op, Operator::Else)),
            "{ty}"
        );
        let sites = ops
            .into_iter()
            .filter_map(|(op, at)| match op {
                Operator::I64Ne if before == 0x52 => Some(at),
                Operator::I32And if before == 0x71 => Some(at),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(sites.len(), 1, "{ty}");
        let mut changed = original.clone();
        assert_eq!(changed[sites[0]], before);
        changed[sites[0]] = after;
        let run = |bytes: &[u8]| Module::parse(bytes).run("run", std::slice::from_ref(&x));
        let correct = run(&original);
        let mutant = run(&changed);
        let solver = solver_for(Bool::and(&[
            x.eq(word(witness)),
            correct.trap.not(),
            mutant.trap,
        ]));
        assert_eq!(solver.check(), SatResult::Sat, "{ty}");
    }
}

#[test]
fn sdk_error_bypasses_tuple_unpack_but_a_success_checks_every_required_field() {
    let bytes = kernel("Result<(Option<Val>,u32),Error>", "bool", "true");
    let mut module = Module::with_imports(&bytes, &[("v", "h", 3), ("v", "g", 2)]);
    let x = BV::new_const("outer_word", 64);
    let payload = BV::new_const("optional_payload", 64);
    let number = BV::new_const("required_field", 64);
    let error = x.extract(7, 0).eq(BV::from_u64(3, 8));
    let vector = x.extract(31, 0).eq(u32v(75));
    // A wrong tuple arity fails in the SDK unpack operation. Either
    // operation may also fail independently of the supplied words.
    let arity = BV::new_const("tuple_arity", 32);
    let unpack_failed = Bool::or(&[arity.ne(u32v(2)), Bool::new_const("unpack_failure")]);
    let pack_failed = Bool::new_const("pack_failure");
    let packed = Bool::and(&[
        vector.clone(),
        unpack_failed.not(),
        number.extract(31, 0).eq(u32v(4)),
    ]);
    let returned = Bool::or(&[error, Bool::and(&[packed.clone(), pack_failed.not()])]);
    module.vector_pair(0, [payload.clone(), number.clone()]);
    let replies = [
        Reply {
            import: 0,
            word: word(2),
            trap: unpack_failed,
        },
        Reply {
            import: 1,
            word: BV::new_const("tuple_handle", 32).concat(u32v(75)),
            trap: pack_failed,
        },
    ];
    let (actual, events) = module.scripted("run", std::slice::from_ref(&x), &replies);
    let pair = [word(4), word((2 << 32) | 4)];
    unsat(
        "Result tuple check and exact optional payload",
        Bool::or(&[
            mismatch(&events[0], &vector, &[x, pair[0].clone(), pair[1].clone()]),
            mismatch(&events[1], &packed, &pair),
            Bool::and(&[
                packed,
                Bool::or(&[
                    events[1].word_at(0).ne(payload),
                    events[1].word_at(8).ne(number),
                ]),
            ]),
            inequivalence(
                actual,
                Outcome {
                    word: word(1),
                    trap: returned.not(),
                },
            ),
        ]),
    );
}

#[test]
fn guarded_wire_projections_keep_the_exact_tag_rules_and_no_second_trap() {
    let x = BV::new_const("guarded_input", 64);
    let args = std::slice::from_ref(&x);
    let is_error = x.extract(7, 0).eq(BV::from_u64(3, 8));
    // Reclassify a host Error as a contract Error with its original code.
    // This makes the selected arm observable for every other category.
    let declared = x.extract(63, 32).concat(u32v(3));
    let normalize = is_error.ite(&declared, &x);
    for (ty, expr, expected) in [
        ("Option<Val>", "if x.is_some() { x.unwrap() } else { Error::from_contract_error(9).to_val() }",
            x.eq(word(2)).ite(&word((9 << 32) | 3),&x)),
        ("Result<Val,Error>", "if x.is_ok() { x.unwrap() } else { Error::from_contract_error(x.unwrap_err().get_code()).to_val() }",
            normalize.clone()),
        ("Result<Val,Error>", "if x.is_err() { Error::from_contract_error(x.unwrap_err().get_code()).to_val() } else { x.unwrap() }",
            normalize),
    ] {
        let bytes = kernel(ty,"Val",expr);
        prove(expr, &bytes, args, total(expected.clone()));
        let ops = operators(&bytes);
        assert!(!ops.iter().any(|(op, _)| matches!(op, Operator::Unreachable)), "{expr}: {ops:?}");
        // Mutate the emitted condition itself. A mismatch must be visible
        // even on a valid SDK input, including a non-contract Error.
        let test = ops.iter().filter_map(|(op,at)| matches!(op,Operator::I64Ne).then_some(*at)).collect::<Vec<_>>();
        let [at]: [usize;1] = test.try_into().unwrap();
        let mut changed = bytes.clone();
        assert_eq!(changed[at], 0x52);
        changed[at] = 0x51;
        let witness = if ty.starts_with("Option") { 2 } else { (8<<8)|3 };
        let distinguish = |bad:&[u8]| {
            let fault = inequivalence(Module::parse(bad).run("run",args), total(expected.clone()));
            let solver = solver_for(Bool::and(&[x.eq(word(witness)), fault]));
            assert_eq!(solver.check(), SatResult::Sat, "{expr}");
        };
        distinguish(&changed);
        if ty.starts_with("Result") {
            // Including one category bit would misclassify a non-contract
            // error as a success. Both masks occupy a two-byte signed LEB.
            let mask = ops.iter().find_map(|(op,at)| matches!(op,Operator::I64Const {value:255}).then_some(*at)).unwrap();
            let mut changed = bytes.clone();
            assert_eq!(&changed[mask..mask+3], &[0x42,0xff,0x01]);
            // Include bit 11 of the word where the witness carries category 8.
            changed[mask + 2] = 0x11;
            distinguish(&changed);
        }
    }
}

#[test]
fn a_separate_unguarded_extraction_still_traps_in_the_same_guest() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract,contractimpl,Error,Val};
        #[contract] pub struct Project;
        #[contractimpl] impl Project {
            pub fn guarded(x:Result<Val,Error>) -> Val reads {} {
                if x.is_ok() { x.unwrap() } else { x.unwrap_err().to_val() }
            }
            pub fn require_ok(x:Result<Val,Error>) -> Val reads {} traps_if { x.is_err() } {
                x.unwrap()
            }
            pub fn require_err(x:Result<Val,Error>) -> Val reads {} traps_if { x.is_ok() } {
                x.unwrap_err().to_val()
            }
        }"#,
    );
    let m = Module::parse(&bytes);
    let x = BV::new_const("mixed_site", 64);
    let error = x.extract(7, 0).eq(BV::from_u64(3, 8));
    for (name, trap) in [
        ("guarded", Bool::from_bool(false)),
        ("require_ok", error.clone()),
        ("require_err", error.not()),
    ] {
        unsat(
            name,
            inequivalence(
                m.run(name, std::slice::from_ref(&x)),
                Outcome {
                    word: x.clone(),
                    trap,
                },
            ),
        );
    }
}
