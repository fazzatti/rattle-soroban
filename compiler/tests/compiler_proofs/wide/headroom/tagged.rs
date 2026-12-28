//! Prove the *decision* to finish in a tagged word or to enter wide
//! arithmetic. The ordinary headroom/word kernels exercise the latter.
//! The internal boundary matrix also runs this unmodified module in Wasmi.
use super::*;
use wasmparser::{BlockType, Operator as Op, Parser, Payload, Validator};

const WIDE: u64 = 2; // Void is disjoint from both Bool and small i128.
const METHODS: [&str; 9] = [
    "add",
    "subtract",
    "less",
    "at_most",
    "greater",
    "at_least",
    "equal",
    "different",
    "capacity",
];

// Keep all caller code, argument checks, import indices and early returns.
// Replace only the continuation following the outer fast-path if. Every
// fallthrough is then observable, even if the wide code would agree.
fn cut_at_wide_entry(bytes: &[u8]) -> (Vec<u8>, Vec<usize>) {
    Validator::new().validate_all(bytes).unwrap();
    let mut cut = bytes.to_vec();
    let mut sites = Vec::new();
    let mut paths = 0;
    for payload in Parser::new(0).parse_all(bytes) {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let [(Op::LocalGet { local_index: 0 }, _), (Op::LocalGet { local_index: 1 }, _), (Op::I64Or, _), (Op::I64Const { value: 64 }, _), (Op::I64And, _), (Op::I64Eqz, _), (
            Op::If {
                blockty: BlockType::Empty,
            },
            _,
        ), ..] = ops.as_slice()
        else {
            continue;
        };
        let mut depth = 1;
        let mut returns = 0;
        let mut scratch = None;
        let mut end = 7;
        while depth > 0 {
            let (op, offset) = &ops[end];
            match op {
                Op::If {
                    blockty: BlockType::Empty,
                } => depth += 1,
                Op::End => depth -= 1,
                Op::Return => returns += 1,
                Op::LocalTee { local_index } if *local_index >= 2 => {
                    assert!(scratch.replace(*local_index).is_none());
                }
                Op::I64GeS if scratch.is_some() => sites.push(*offset),
                Op::LocalGet { .. }
                | Op::I64Const { .. }
                | Op::I64Add
                | Op::I64Sub
                | Op::I64Xor
                | Op::I64And
                | Op::I64Eq
                | Op::I64Ne
                | Op::I64LtS
                | Op::I64LeS
                | Op::I64GtS
                | Op::I64GeS
                | Op::I64ExtendI32U
                | Op::Unreachable => {}
                _ => panic!("unexpected operation before wide entry: {op:?}"),
            }
            end += 1;
        }
        assert_eq!(returns, 1);
        // In particular there is no surviving assignment to either input
        // and the overflowed tentative sum cannot be read by the fallback.
        if let Some(s) = scratch {
            assert!(!ops[end..].iter().any(|(op, _)| matches!(
                op, Op::LocalGet { local_index } if *local_index == s
            )));
        }
        let start = ops[end].1;
        let tail = &mut cut[start..ops.last().unwrap().1];
        tail.fill(0x01); // nop, preserving every code and section length
        tail[..2].copy_from_slice(&[0x42, WIDE as u8]); // i64.const
        paths += 1;
    }
    assert_eq!(paths, METHODS.len());
    assert_eq!(sites.len(), 2);
    (cut, sites)
}

fn module(bytes: &[u8]) -> Module<'_> {
    // The auxiliary exports must activate the actual shared codec. Order
    // is immaterial here because no host call is allowed before the cut.
    let mut imports = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::ImportSection(entries) = payload.unwrap() {
            for entry in entries {
                let entry = entry.unwrap();
                let n = match (entry.module, entry.name) {
                    ("b", "_" | "0") => 1,
                    ("b", "1") => 4,
                    ("b", "3") => 2,
                    _ => panic!("unexpected codec import {entry:?}"),
                };
                imports.push((entry.module, entry.name, n));
            }
        }
    }
    let mut sorted = imports.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        [("b", "0", 1), ("b", "1", 4), ("b", "3", 2), ("b", "_", 1)]
    );
    Module::with_imports(bytes, &imports)
}

fn mismatch(m: &Module<'_>, name: &str) -> Bool {
    let x = BV::new_const("left", 64);
    let y = BV::new_const("right", 64);
    let f = FORMATS[3];
    let small = Bool::and(&[f.immediate(&x), f.immediate(&y)]);
    let mut trap = Bool::and(&[f.valid(&x), f.valid(&y)]).not();
    // Compare with exact arithmetic on independently sign-extended payloads,
    // including room for i128::MAX - a negative small integer.
    let a = x.extract(63, 8).sign_ext(73);
    let b = y.extract(63, 8).sign_ext(73);
    let value = match name {
        "add" | "subtract" => {
            let exact = if name == "add" {
                a.bvadd(&b)
            } else {
                a.bvsub(&b)
            };
            let payload = exact.extract(55, 0);
            payload
                .sign_ext(73)
                .eq(&exact)
                .ite(&payload.concat(BV::from_u64(11, 8)), &word(WIDE))
        }
        "less" => flag(a.bvslt(&b), 64),
        "at_most" => flag(a.bvsle(&b), 64),
        "greater" => flag(a.bvsgt(&b), 64),
        "at_least" => flag(a.bvsge(&b), 64),
        "equal" => flag(a.eq(&b), 64),
        "different" => flag(a.ne(&b), 64),
        "capacity" => {
            let max = word(i64::MAX as u64).concat(word(u64::MAX)).zero_ext(1);
            let remaining = max.bvsub(&b);
            trap = Bool::or(&[trap, Bool::and(&[small.clone(), remaining.bvsgt(&max)])]);
            flag(a.bvsle(&remaining), 64)
        }
        _ => unreachable!(),
    };
    let expected = Outcome {
        trap,
        word: small.ite(&value, &word(WIDE)),
    };
    inequivalence(m.run(name, &[x, y]), expected)
}

#[test]
fn every_tag_pair_and_signed_result_selects_the_correct_path() {
    let (bytes, sites) = cut_at_wide_entry(&artifact(contract::SOURCE));
    let m = module(&bytes);
    for name in METHODS {
        unsat(name, mismatch(&m, name));
    }

    // Unsigned >= 0 accepts a wrapped payload instead of promoting a
    // perfectly representable i128. Each operation needs its own witness.
    let mut mutant = bytes;
    for site in sites {
        assert_eq!(mutant[site], 0x59);
        mutant[site] = 0x5a; // i64.ge_s -> i64.ge_u
    }
    let bad = module(&mutant);
    for name in ["add", "subtract"] {
        assert_eq!(
            solver_for(mismatch(&bad, name)).check(),
            SatResult::Sat,
            "{name}"
        );
    }
}
