//! Prove the boundaries and both transitions of the emitted divider separately.
//! The cuts observe every live loop input and admit all possible outputs.
//! No compiler IR, intern table or contract proof is used as an oracle.
use super::*;
use std::ops::Range;
use wasm_encoder::{Encode, Instruction as I};
use wasmparser::{BlockType, Operator as Op, Parser, Payload, Validator};

#[path = "division/digits.rs"]
mod digits;
#[path = "division/log.rs"]
mod log;
#[path = "division/replay.rs"]
pub(super) mod replay;
#[path = "division/round.rs"]
mod round;

// Three parameters followed by eight temporary i64s. Before normalization the
// low quotient holds the unprocessed dividend and R is the high remainder.
const Q_LO: u32 = 3;
const R_LO: u32 = 4;
const D_LO: u32 = 5;
const R_HI: u32 = 8;
const LEFT: u32 = 9;
const WIDTH: u32 = 10;

struct Kernel {
    native: [usize; 4],
    initial: usize,
    short: Range<usize>,
    digit: digits::Step,
    block: Range<usize>,
    prefix: Range<usize>,
    step: Range<usize>,
    compare: usize,
    borrow: usize,
}

impl Kernel {
    fn read(bytes: &[u8]) -> Self {
        Validator::new().validate_all(bytes).unwrap();
        let mut found = None;
        for p in Parser::new(0).parse_all(bytes) {
            let Payload::CodeSectionEntry(f) = p.unwrap() else {
                continue;
            };
            let ops = f
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            let mut headers = ops.iter().enumerate().filter_map(|(index, (op, _))| {
                if let Op::Loop { blockty } = op {
                    assert_eq!(*blockty, BlockType::Empty);
                    Some(index)
                } else {
                    None
                }
            });
            let Some(short) = headers.next() else {
                continue;
            };
            assert!(found.is_none(), "unexpected second loop helper");
            let start = headers.next().expect("no full-width fallback");
            assert!(headers.next().is_none());
            let set = ops[..short]
                .iter()
                .position(|(op, _)| matches!(op, Op::LocalSet { local_index: LEFT }))
                .unwrap();
            assert!(matches!(ops[set - 1].0, Op::I64Const { .. }));
            let back = short
                + ops[short..start]
                    .iter()
                    .position(|(op, _)| matches!(op, Op::BrIf { relative_depth: 0 }))
                    .unwrap();
            assert!(matches!(ops[back + 1].0, Op::End));
            assert!(matches!(ops[back + 2].0, Op::Else));
            let digit = digits::Step::read(&ops[short + 1..=back]);
            let init = back + 3;
            let mut native = vec![];
            let mut cmp = None;
            let mut borrow = None;
            let mut tail = None;
            for (i, (op, pc)) in ops.iter().enumerate() {
                if (short..init).contains(&i) {
                    continue;
                }
                match op {
                    Op::I64DivU | Op::I64RemU => {
                        assert!(i < short);
                        assert_eq!(matches!(op, Op::I64DivU), matches!(native.len(), 0 | 3));
                        native.push(*pc);
                    }
                    Op::Loop { .. } => assert_eq!(i, start),
                    Op::BrIf { relative_depth: 0 } if i > start => {
                        assert!(tail.replace(i).is_none());
                        assert!(matches!(ops[i + 1].0, Op::End));
                    }
                    _ if i < start || tail.is_some() => {}
                    Op::I64GeU => assert!(cmp.replace(*pc).is_none()),
                    Op::I64LtU => assert!(borrow.replace(*pc).is_none()),
                    Op::LocalSet { local_index } | Op::LocalTee { local_index } => {
                        assert!(matches!(*local_index, Q_LO | R_LO | R_HI | LEFT))
                    }
                    Op::LocalGet { .. }
                    | Op::I64Const { .. }
                    | Op::I64Shl
                    | Op::I64ShrU
                    | Op::I64Or
                    | Op::I64GtU
                    | Op::I64Eq
                    | Op::I32And
                    | Op::I32Or
                    | Op::I64ExtendI32U
                    | Op::I64Sub
                    | Op::I32WrapI64
                    | Op::If {
                        blockty: BlockType::Empty,
                    }
                    | Op::End => {}
                    _ => panic!("unexpected round instruction {op:?}"),
                }
            }
            let tail = tail.unwrap();
            // The fallback arm includes the normalization followed by
            // the one-bit transition. Check these pieces independently.
            for (op, _) in &ops[init..start] {
                match op {
                    Op::LocalSet { local_index } | Op::LocalTee { local_index } => {
                        assert!(matches!(*local_index, Q_LO | R_LO | R_HI | LEFT | WIDTH))
                    }
                    Op::LocalGet { .. }
                    | Op::I64Const { .. }
                    | Op::I64Clz
                    | Op::I64Add
                    | Op::I64Sub
                    | Op::I64Eqz
                    | Op::I64LtU
                    | Op::Select
                    | Op::I64ShrU
                    | Op::I64Shl
                    | Op::I64Or
                    | Op::If {
                        blockty: BlockType::Empty,
                    }
                    | Op::End => {}
                    _ => panic!("unexpected division prefix instruction {op:?}"),
                }
            }
            found = Some(Self {
                native: native.try_into().unwrap(),
                initial: ops[set - 1].1,
                short: ops[short].1..ops[back + 2].1,
                digit,
                block: ops[init].1..ops[tail + 2].1,
                prefix: ops[init].1..ops[start].1,
                step: ops[start + 1].1..ops[tail].1,
                compare: cmp.unwrap(),
                borrow: borrow.unwrap(),
            });
        }
        found.expect("no native divider loop")
    }

    // Repurpose existing unary and binary imports only in this test copy.
    // Every substituted operator has a known result width. The observation
    // validates its arguments and guard, then supplies a free result word.
    fn cut(&self, bytes: &[u8]) -> Vec<u8> {
        let mut code = Vec::new();
        let mut from = self.native[0];
        for pc in self.native {
            code.extend_from_slice(&bytes[from..pc]);
            I::Call(2).encode(&mut code);
            from = pc + 1;
        }
        for (block, wide) in [(&self.short, false), (&self.block, true)] {
            code.extend_from_slice(&bytes[from..block.start]);
            for i in Q_LO..=LEFT {
                I::LocalGet(i).encode(&mut code);
                I::Call(0).encode(&mut code);
                if matches!(i, Q_LO | R_LO) || (wide && i == R_HI) {
                    I::LocalSet(i).encode(&mut code);
                } else {
                    I::Drop.encode(&mut code);
                }
            }
            I::I64Const(0).encode(&mut code);
            I::LocalSet(LEFT).encode(&mut code);
            from = block.end;
        }
        let mut cut = bytes.to_vec();
        let dst = &mut cut[self.native[0]..self.block.end];
        assert!(code.len() <= dst.len());
        dst.fill(0x01); // nop
        dst[..code.len()].copy_from_slice(&code);
        cut
    }
}

pub(super) fn probe(t: &mut Trace, enabled: &Bool, args: Vec<BV>) -> BV {
    let result = BV::new_const(format!("cut{}", t.events.len()), 64);
    t.replies.push(Reply {
        import: if args.len() == 1 { 0 } else { 2 },
        word: result.clone(),
        trap: Bool::from_bool(false),
    });
    t.events.push(Event {
        enabled: enabled.clone(),
        args,
        memory: wasm::empty_memory(),
    });
    result
}

// Prove a word-level expression for negation once, then use it as the
// specification at the divider's sign boundaries. The unsigned comparison
// below is a borrow out of the low 64 bits.
fn opposite(v: &BV) -> BV {
    let hi = v.extract(127, 64);
    let lo = v.extract(63, 0);
    hi.bvneg()
        .bvsub(flag(lo.ne(word(0)), 64))
        .concat(lo.bvneg())
}

#[test]
fn limb_negation_matches_full_width_twos_complement() {
    let v = BV::new_const("signed_division_value", 128);
    unsat("two-limb negation", opposite(&v).ne(v.bvneg()));
}

fn mismatch(f: Format, bytes: &[u8], op: &str) -> Bool {
    let cut = Kernel::read(bytes).cut(bytes);
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let mut t = Trace {
        trap: Bool::and(&[f.valid(&x), f.valid(&y)]).not(),
        events: vec![],
        replies: vec![],
    };
    let a = f.unpack(&x, &mut t);
    let b = f.unpack(&y, &mut t);
    let zero = word(0).concat(word(0));
    let signed = Bool::from_bool(f.signed);
    let min = word(1 << 63).concat(word(0));
    let overflow = Bool::and(&[signed.clone(), a.eq(&min), b.eq(zero.bvnot())]);
    let fault = Bool::or(&[b.eq(&zero), overflow]);
    let none = if op.contains("checked") {
        fault
    } else {
        t.trap = Bool::or(&[t.trap, fault]);
        Bool::from_bool(false)
    };
    let neg = |v: &BV| Bool::and(&[signed.clone(), v.bvslt(&zero)]);
    let sx = neg(&a);
    let sy = neg(&b);
    let a = sx.ite(&opposite(&a), &a);
    let d = sy.ite(&opposite(&b), &b);
    let lo = a.extract(63, 0);
    let hi = a.extract(127, 64);
    let dl = d.extract(63, 0);
    let dh = d.extract(127, 64);
    let enough = a.bvuge(&d);
    let small = dh.eq(word(0));
    let divide = Bool::and(&[t.trap.not(), none.not(), enough.clone()]);
    let first = Bool::and(&[divide.clone(), small.clone()]);
    let qh = probe(&mut t, &first, vec![hi.clone(), dl.clone()]);
    let rh = probe(&mut t, &first, vec![hi.clone(), dl.clone()]);
    let qh = small.ite(&qh, &word(0));
    let carry = small.ite(&rh, &hi);
    let fast = Bool::and(&[small, carry.eq(word(0))]);
    let last = Bool::and(&[divide.clone(), fast.clone()]);
    let direct_r = probe(&mut t, &last, vec![lo.clone(), dl.clone()]);
    let direct_q = probe(&mut t, &last, vec![lo.clone(), dl.clone()]);
    let enter = Bool::and(&[divide, fast.not()]);
    let short = d.bvult(word(1 << 63).zero_ext(64));
    let digits = Bool::and(&[enter.clone(), short.clone()]);
    let bits = Bool::and(&[enter, short.not()]);
    let entry = [lo, carry, dl.clone(), dh, qh.clone(), word(0), word(64)];
    let [qs, rs, ..] = entry.clone().map(|v| probe(&mut t, &digits, vec![v]));
    let [ql, rl, _, _, _, rh, _] = entry.map(|v| probe(&mut t, &bits, vec![v]));
    let ql = short.ite(&qs, &ql);
    let rest = short.ite(&rs.zero_ext(64), &rh.concat(rl));
    let quotient = enough.ite(&qh.concat(fast.ite(&direct_q, &ql)), &zero);
    let rem = enough.ite(&fast.ite(&direct_r.zero_ext(64), &rest), &a);
    let expected = if op.contains("euclid") {
        Bool::and(&[sx, rem.ne(&zero)]).ite(&d.bvsub(&rem), &rem)
    } else if op.contains("rem") || op.contains('%') {
        sx.ite(&opposite(&rem), &rem)
    } else {
        sx.xor(&sy).ite(&opposite(&quotient), &quotient)
    };
    let encoded = f.pack(&expected, &none, &mut t);
    let (out, events) = Module::with_imports(&cut, f.imports).scripted("run", &[x, y], &t.replies);
    Bool::or(&[
        // Native i64.div_u and rem_u are total only on these live paths.
        Bool::and(&[Bool::or(&[first, last]), dl.eq(word(0))]),
        t.counterexample(out, &events, encoded),
    ])
}

const OPS: [&str; 6] = [
    "x / y",
    "x % y",
    "x.rem_euclid(y)",
    "x.checked_div(y)",
    "x.checked_rem(y)",
    "x.checked_rem_euclid(y)",
];

#[test]
fn all_modes_check_host_guards_initial_state_signs_and_final_packing() {
    let sample = FORMATS[2].bytes(OPS[0]);
    let common = Kernel::read(&sample);
    for f in [FORMATS[2], FORMATS[3]] {
        for op in OPS {
            let bytes = f.bytes(op);
            let k = Kernel::read(&bytes);
            assert_eq!(&bytes[k.short], &sample[common.short.clone()]);
            assert_eq!(&bytes[k.step], &sample[common.step.clone()]);
            assert_eq!(&bytes[k.prefix], &sample[common.prefix.clone()]);
            bitvector_unsat(
                &format!("{} {op} division boundaries", f.ty),
                mismatch(f, &bytes, op),
            );
        }
    }
}

#[test]
fn strict_and_checked_modes_share_one_divider_per_integer_type() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub struct Ratios;
        #[contractimpl] impl Ratios {
            pub fn divide(x:i128,y:i128)->i128 reads {} {x/y}
            pub fn signed(x:i128,y:i128)->Option<i128> reads {} {x.checked_rem(y)}
            pub fn euclidean(x:i128,y:i128)->i128 reads {} {x.rem_euclid(y)}
            pub fn quotient(x:u128,y:u128)->Option<u128> reads {} {x.checked_div(y)}
            pub fn remainder(x:u128,y:u128)->u128 reads {} {x%y}
        }"#,
    );
    let mut imports = vec![];
    let mut loops = vec![];
    for p in Parser::new(0).parse_all(&bytes) {
        match p.unwrap() {
            Payload::ImportSection(section) => {
                for i in section {
                    let i = i.unwrap();
                    imports.push((i.module, i.name));
                }
            }
            Payload::CodeSectionEntry(f) => {
                let mut count = 0;
                for op in f.get_operators_reader().unwrap() {
                    count += usize::from(matches!(op.unwrap(), Op::Loop { .. }));
                }
                if count != 0 {
                    loops.push(count);
                }
            }
            _ => {}
        }
    }
    imports.sort_unstable();
    assert_eq!(
        imports,
        ["3", "4", "5", "6", "7", "8"].map(|name| ("i", name))
    );
    assert_eq!(loops, [2, 2]);
}
