//! Recover the actual native loop, including its entry and exit edges.
//! Prove one iteration on fresh words. Outside it, observe the operands
//! of each wide-digit product and quotient before substituting arbitrary
//! answers. The arithmetic proofs in math.rs justify their true values.
use super::*;
use division::{
    probe,
    replay::{guest, Answer},
};
use std::ops::Range;
use wasm_encoder::{self as w, Encode, Instruction as I, ValType::I64};
use wasmparser::{BlockType, Operator as Op, Parser, Payload, Validator};

#[path = "root/math.rs"]
mod math;

struct Kernel {
    block: Range<usize>,
    seed: Range<usize>,
    stop: Range<usize>,
    next: Range<usize>,
    n: u32,
    s: u32,
    q: u32,
    binary: Vec<usize>,
    correction: Option<usize>,
}

impl Kernel {
    fn read(bytes: &[u8], width: u32) -> Self {
        Validator::new().validate_all(bytes).unwrap();
        let mut found = None;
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
            let Some(head) = ops.iter().position(|(op, _)| matches!(op, Op::Loop { .. })) else {
                continue;
            };
            assert!(found.is_none());
            let begin = ops[..head]
                .iter()
                .rposition(|(op, _)| matches!(op, Op::Block { .. }))
                .unwrap();
            let exit = head
                + ops[head..]
                    .iter()
                    .position(|(op, _)| matches!(op, Op::BrIf { .. }))
                    .unwrap();
            let back = exit
                + ops[exit..]
                    .iter()
                    .position(|(op, _)| matches!(op, Op::Br { .. }))
                    .unwrap();
            let end = back + 3;
            // The zero edge leaves the original s unchanged. In the
            // full adapter proof that local must arrive as zero.
            let [(
                Op::Block {
                    blockty: BlockType::Empty,
                },
                _,
            ), (Op::LocalGet { local_index: n }, _), (Op::I64Eqz, _), (Op::BrIf { relative_depth: 0 }, _)] =
                &ops[begin..begin + 4]
            else {
                panic!("native zero branch")
            };
            let [(Op::LocalSet { local_index: s }, _), (
                Op::Loop {
                    blockty: BlockType::Empty,
                },
                _,
            ), (Op::LocalGet { local_index: x }, _), (Op::LocalGet { local_index: y }, _), (Op::I64DivU, _), (Op::LocalTee { local_index: q }, _)] =
                &ops[head - 1..head + 5]
            else {
                panic!("native quotient")
            };
            assert_eq!((n, s), (x, y));
            assert!(n != s && s != q && q != n);
            assert!(matches!(ops[exit].0, Op::BrIf { relative_depth: 1 }));
            let [(Op::LocalSet { local_index: i }, _), (Op::Br { relative_depth: 0 }, _), (Op::End, _), (Op::End, _)] =
                &ops[back - 1..end]
            else {
                panic!("native back edge")
            };
            assert_eq!(i, s);
            // Fragment evaluation may observe locals but cannot modify
            // any. Only s can escape the cut. In particular the quotient
            // temporary must not be live after the loop.
            for (op, _) in ops[begin + 4..head - 1]
                .iter()
                .chain(&ops[head + 5..exit])
                .chain(&ops[exit + 1..back - 1])
            {
                assert!(matches!(
                    op,
                    Op::LocalGet { .. }
                        | Op::I64Const { .. }
                        | Op::I64Clz
                        | Op::I64ShrU
                        | Op::I64Shl
                        | Op::I64GeU
                        | Op::I64Add
                        | Op::I64Sub
                ));
            }
            let mut binary = vec![];
            let mut correction = None;
            for (op, pc) in &ops[end..] {
                match op {
                    Op::I64Mul | Op::I64DivU | Op::I64RemU => {
                        assert!(matches!(
                            (binary.len(), op),
                            (0 | 3, Op::I64Mul) | (1, Op::I64DivU) | (2, Op::I64RemU)
                        ));
                        binary.push(*pc);
                    }
                    Op::I64GtU => assert!(correction.replace(*pc).is_none()),
                    Op::LocalGet { local_index: i } => assert_ne!(i, q),
                    Op::Loop { .. } => panic!("unexpected second loop"),
                    _ => {}
                }
            }
            assert_eq!(binary.len(), if width == 128 { 4 } else { 0 });
            let section = |i: usize, j: usize| ops[i].1..ops[j].1;
            found = Some(Self {
                block: section(begin, end),
                seed: section(begin + 4, head - 1),
                stop: section(head + 5, exit),
                next: section(exit + 1, back - 1),
                n: *n,
                s: *s,
                q: *q,
                binary,
                correction,
            });
        }
        found.expect("missing native root")
    }

    // Reuse existing unary and binary import signatures in an instrumented
    // copy. The removed block supplies enough space to preserve all offsets
    // after the final substituted product.
    fn cut(&self, bytes: &[u8]) -> Vec<u8> {
        let mut replacement = Vec::new();
        for op in [
            I::LocalGet(self.s),
            I::Call(0),
            I::Drop,
            I::LocalGet(self.n),
            I::Call(0),
            I::LocalSet(self.s),
        ] {
            op.encode(&mut replacement);
        }
        let mut at = self.block.end;
        for &pc in &self.binary {
            replacement.extend_from_slice(&bytes[at..pc]);
            I::Call(2).encode(&mut replacement);
            at = pc + 1;
        }
        let mut cut = bytes.to_vec();
        let body = &mut cut[self.block.start..at];
        body.fill(0x01); // nop
        body[..replacement.len()].copy_from_slice(&replacement);
        cut
    }

    fn iteration(&self, bytes: &[u8]) -> Bool {
        let locals = (0..=self.n.max(self.s).max(self.q))
            .map(|i| BV::new_const(format!("root_local_{i}"), 64))
            .collect::<Vec<_>>();
        let n = &locals[self.n as usize];
        let s = &locals[self.s as usize];
        let q = &locals[self.q as usize];
        let fragment = |region: Range<usize>, guard: bool| {
            let mut m = w::Module::new();
            let mut types = w::TypeSection::new();
            types.ty().function(vec![I64; locals.len()], [I64]);
            m.section(&types);
            m.section(w::FunctionSection::new().function(0));
            m.section(w::ExportSection::new().export("part", w::ExportKind::Func, 0));
            let mut body = w::Function::new([]);
            if guard {
                // local.tee q leaves the quotient on the operand stack.
                body.instruction(&I::LocalGet(self.q));
            }
            body.raw(bytes[region].iter().copied());
            if guard {
                body.instruction(&I::I64ExtendI32U);
            }
            body.instruction(&I::End);
            m.section(w::CodeSection::new().function(&body));
            Module::parse(&m.finish()).run("part", &locals)
        };
        // For 4^i <= n < 4^(i+1), the seed 2^(i+1) is strictly
        // greater than sqrt(n). No leading-zero operation in the oracle.
        let upper = (0..32).fold(word(0), |v, i| {
            n.bvuge(word(1 << (2 * i))).ite(&word(2 << i), &v)
        });
        let seed = fragment(self.seed.clone(), false);
        let stop = fragment(self.stop.clone(), true);
        let next = fragment(self.next.clone(), false);
        let mean = s.zero_ext(1).bvadd(q.zero_ext(1)).extract(64, 1);
        Bool::or(&[
            seed.trap,
            stop.trap,
            next.trap,
            Bool::and(&[n.ne(word(0)), seed.word.ne(upper)]),
            stop.word.ne(flag(q.bvuge(s), 64)),
            Bool::and(&[q.bvult(s), s.bvule(word(1 << 32)), next.word.ne(mean)]),
        ])
    }
}

// In a normalized 128-bit value the leading nonzero bit occupies one
// of the two highest positions. A zero upper limb uses the entire low
// limb as a native input, with no final digit.
fn normalize(hi: &BV) -> BV {
    (0..32).fold(word(64), |shift, i| {
        hi.bvuge(word(1 << (2 * i))).ite(&word(62 - 2 * i), &shift)
    })
}

fn mismatch(f: Format, bytes: &[u8], k: &Kernel, checked: bool) -> Bool {
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let mut t = Trace {
        trap: Bool::and(&[f.valid(&x), f.valid(&y)]).not(),
        events: vec![],
        replies: vec![],
    };
    let small = f.immediate(&x);
    let negative = if f.signed {
        let sign = t.call(
            usize::from(f.width == 128),
            small.not(),
            std::slice::from_ref(&x),
        );
        small.ite(&x.bvslt(word(0)), &sign.bvslt(word(0)))
    } else {
        Bool::from_bool(false)
    };
    if !checked {
        t.trap = Bool::or(&[t.trap, negative.clone()]);
    }
    let read = |part, t: &mut Trace| {
        let half = t.call(
            part,
            Bool::and(&[small.not(), negative.not()]),
            std::slice::from_ref(&x),
        );
        let immediate = f.extend(&x.extract(63, 8), f.width - 56);
        let bit = 64 * part as u32;
        small.ite(&immediate.extract(bit + 63, bit), &half)
    };
    let low = read(0, &mut t);
    let high = if f.width == 128 {
        read(1, &mut t)
    } else {
        word(0)
    };
    let shift = normalize(&high);
    let normalized = high.concat(&low).bvshl(shift.zero_ext(64));
    let h = normalized.extract(127, 64);
    let l = normalized.extract(63, 0);
    let active = Bool::and(&[t.trap.not(), negative.not()]);
    let _ = probe(&mut t, &active, vec![word(0)]);
    let a = probe(&mut t, &active, vec![h.clone()]);
    let expected = if f.width == 128 {
        let digit = Bool::and(&[active, high.ne(word(0))]);
        let sq = probe(&mut t, &digit, vec![a.clone(), a.clone()]);
        // Use full-width concatenations for both the next numerator
        // and the residual. math.rs proves the omitted carry bounds.
        let d = h.bvsub(sq).extract(32, 0).concat(l.extract(63, 33));
        let g = probe(&mut t, &digit, vec![d.clone(), a.clone()]);
        let r = probe(&mut t, &digit, vec![d, a.clone()]);
        let square = probe(&mut t, &digit, vec![g.clone(), g.clone()]);
        let residual = r.concat(l.extract(32, 0));
        let borrow = square.zero_ext(33).bvugt(&residual);
        // The true quotient is at most B. Leave the upper bits free
        // here to check all the connections even for arbitrary replies.
        let correction = g.extract(63, 32).bvor(flag(borrow, 32)).zero_ext(32);
        let candidate = a.extract(31, 0).concat(u32v(0)).bvadd(g);
        let root = candidate.bvsub(correction).bvlshr(shift.bvlshr(word(1)));
        let result = high.eq(word(0)).ite(&a, &root);
        f.pack(&result.zero_ext(64), &negative, &mut t)
    } else {
        negative.ite(&word(2), &a.extract(55, 0).concat(BV::from_u64(f.small, 8)))
    };
    if checked {
        // checked_isqrt constructs Some after the root has been packed.
        // Even an arbitrary successful object reply must not turn that
        // path into None by returning the Void sentinel.
        t.trap = Bool::or(&[t.trap, Bool::and(&[negative.not(), expected.eq(word(2))])]);
    }
    let imports = if f.width == 128 {
        f.imports
    } else {
        &f.imports[..1]
    };
    let cut = k.cut(bytes);
    let (out, events) = Module::with_imports(&cut, imports).scripted("run", &[x, y], &t.replies);
    t.counterexample(out, &events, expected)
}

#[test]
fn native_transition_and_all_wide_digit_operands_are_connected_to_the_export() {
    for f in FORMATS {
        for checked in [false, true].into_iter().filter(|&c| !c || f.signed) {
            let bytes = f.bytes(if checked {
                "x.checked_isqrt()"
            } else {
                "x.isqrt()"
            });
            let k = Kernel::read(&bytes, f.width);
            let tag = format!("{} checked={checked}", f.ty);
            bitvector_unsat(
                &format!("{tag} native square root step"),
                k.iteration(&bytes),
            );
            bitvector_unsat(
                &format!("{tag} root entry, normalization, correction and packing"),
                mismatch(f, &bytes, &k, checked),
            );
        }
    }
}

#[test]
fn a_lower_seed_and_a_wrong_equality_correction_have_concrete_witnesses() {
    let f = FORMATS[0];
    let bytes = f.bytes("x.isqrt()");
    let k = Kernel::read(&bytes, f.width);
    let mut mutant = bytes.clone();
    let at = k.seed.start;
    assert_eq!(&mutant[at..at + 4], &[0x42, 1, 0x42, 32]);
    mutant[at + 3] = 31;
    let n = BV::new_const(format!("root_local_{}", k.n), 64);
    assert_eq!(
        solver_for(Bool::and(&[n.eq(word(9)), k.iteration(&mutant)])).check(),
        SatResult::Sat
    );
    assert_eq!(guest(f, &bytes)(9, 0), Answer::Value(3));
    assert_eq!(guest(f, &mutant)(9, 0), Answer::Value(2));

    let f = FORMATS[2];
    let bytes = f.bytes("x.isqrt()");
    let k = Kernel::read(&bytes, f.width);
    let mut mutant = bytes.clone();
    let at = k.correction.unwrap();
    assert_eq!(mutant[at], 0x56);
    // i64.gt_u -> i64.ge_u, subtract even for an exact square.
    mutant[at] = 0x5a;
    // Pin every arithmetic observation to the real trace for 2^64:
    // H=2^62, a=2^31, L=D=g=r=0. The two object reads succeed, and the
    // result fits the immediate representation on both paths.
    let eq = |name: &str, value| BV::new_const(name, 64).eq(word(value));
    let witness = Bool::and(&[
        eq("x", u64::from(f.object)),
        eq("y", f.small),
        Bool::new_const("failed0").not(),
        Bool::new_const("failed1").not(),
        eq("reply0", 0),
        eq("reply1", 1),
        eq("cut3", 1 << 31),
        eq("cut4", 1 << 62),
        eq("cut5", 0),
        eq("cut6", 0),
        eq("cut7", 0),
        mismatch(f, &mutant, &k, false),
    ]);
    assert_eq!(solver_for(witness).check(), SatResult::Sat);
    assert_eq!(guest(f, &bytes)(1 << 64, 0), Answer::Value(1 << 32));
    assert_eq!(guest(f, &mutant)(1 << 64, 0), Answer::Value((1 << 32) - 1));
}

#[test]
fn exact_squares_and_their_neighbors_match_rust_for_every_normalization() {
    let mut samples = vec![
        0,
        1,
        2,
        3,
        u128::MAX,
        0x7936_ade1_8845_7301_cafe_0123_ffff_feff,
    ];
    for i in 0..128 {
        let x = 1u128 << i;
        samples.extend([x - 1, x, x + 1]);
    }
    // Include a quotient equal to 2^32 both with and without a
    // carry out of the 64-bit candidate.
    for root in [(1u128 << 31) + 1, 1u128 << 32] {
        let top = (root * root - 1) << 64;
        samples.extend([top, top | u128::from(u64::MAX)]);
    }
    for i in 0..64 {
        for root in [(1u128 << i) + 1, (2u128 << i) - 1] {
            let square = root * root;
            samples.extend([square - 1, square, square + 1]);
        }
    }
    samples.sort_unstable();
    samples.dedup();
    for f in FORMATS {
        for checked in [false, true].into_iter().filter(|&c| !c || f.signed) {
            let bytes = f.bytes(if checked {
                "x.checked_isqrt()"
            } else {
                "x.isqrt()"
            });
            let mut run = guest(f, &bytes);
            for &raw in &samples {
                if f.width == 64 && raw > u128::from(u64::MAX) {
                    continue;
                }
                let x = if f.width == 64 && f.signed {
                    raw as i64 as i128 as u128
                } else {
                    raw
                };
                let expected = if f.signed && (x as i128) < 0 {
                    if checked {
                        Answer::Absent
                    } else {
                        Answer::Trap
                    }
                } else {
                    Answer::Value(x.isqrt())
                };
                assert_eq!(run(x, 0), expected, "{} checked={checked} x={x:x}", f.ty);
            }
        }
    }
}
