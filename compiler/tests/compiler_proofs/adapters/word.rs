//! Compare the upper payload of each emitted operation with a width-32
//! bit-vector calculation. Both low halves remain independently symbolic.
use super::super::super::compile;
use super::*;

#[test]
fn tagged_logical_and_wrapping_results_match_word_arithmetic() {
    let args = ["left", "right"].map(|n| BV::new_const(n, 64));
    let [a, b] = args.each_ref().map(|n| n.extract(63, 32));
    for (ty, tag) in [("u32", 4), ("i32", 5)] {
        let tag = u32v(tag);
        let malformed = Bool::or(&args.each_ref().map(|n| n.extract(31, 0).ne(&tag)));
        for (source, result) in [
            ("a & b", a.bvand(&b)),
            ("a | b", a.bvor(&b)),
            ("a ^ b", a.bvxor(&b)),
            ("a.wrapping_add(b)", a.bvadd(&b)),
            ("a.wrapping_sub(b)", a.bvsub(&b)),
            ("a.wrapping_mul(b)", a.bvmul(&b)),
        ] {
            let bytes = compile(&format!("a:{ty},b:{ty}"), ty, source);
            let wrong = |m: &Module<'_>| {
                inequivalence(
                    m.run("run", &args),
                    Outcome {
                        word: result.concat(&tag),
                        trap: malformed.clone(),
                    },
                )
            };
            let module = Module::parse(&bytes);
            unsat(&format!("{ty} {source}"), wrong(&module));
            if source == "a ^ b" {
                // A single use fits in the caller. No scratch locals or
                // two unboxings should be needed to compute the xor.
                let ops = body(&module, module.exports["run"]);
                let offset = unique(
                    ops.iter()
                        .filter_map(|(op, i)| matches!(op, Op::I64Xor).then_some(*i)),
                );
                assert!(!ops
                    .iter()
                    .any(|(op, _)| matches!(op, Op::I64ShrU | Op::I64ShrS | Op::I64And)));
                let mut changed = bytes.clone();
                assert_eq!(changed[offset], 0x85);
                changed[offset] = 0x84; // i64.or
                let input = witness(wrong(&Module::parse(&changed)), malformed.not(), &args);
                let v = replay(&bytes, "run", &input);
                let w = replay(&changed, "run", &input);
                assert_ne!(v, w);
                assert_eq!(v, (input[0] ^ input[1]) | (input[0] & 0xffff_ffff));
                assert_eq!(w, input[0] | input[1]);
            }
        }
    }
}

#[test]
fn narrow_bitwise_results_keep_signed_and_unsigned_extensions() {
    let args = ["x", "y"].map(|n| BV::new_const(n, 64));
    for (carrier, tag) in [("u32", 4), ("i32", 5)] {
        let tag = u32v(tag);
        let bad = Bool::or(&args.each_ref().map(|n| n.extract(31, 0).ne(&tag)));
        for bits in [8, 16] {
            let ty = format!("{}{bits}", &carrier[..1]);
            let [x, y] = args.each_ref().map(|n| n.extract(31 + bits, 32));
            for (op, answer) in [("&", x.bvand(&y)), ("|", x.bvor(&y)), ("^", x.bvxor(&y))] {
                let bytes = compile(
                    &format!("x:{carrier},y:{carrier}"),
                    carrier,
                    &format!("((x as {ty}) {op} (y as {ty})) as {carrier}"),
                );
                let high = if carrier == "u32" {
                    answer.zero_ext(32 - bits)
                } else {
                    answer.sign_ext(32 - bits)
                };
                unsat(
                    &format!("narrow {ty} {op}"),
                    inequivalence(
                        Module::parse(&bytes).run("run", &args),
                        Outcome {
                            word: high.concat(&tag),
                            trap: bad.clone(),
                        },
                    ),
                );
            }
        }
    }
}

#[test]
fn saturating_narrow_arithmetic_clamps_the_exact_product_or_sum() {
    let args = ["left", "right"].map(|n| BV::new_const(n, 64));
    for (carrier, tag, signed) in [("u32", 4, false), ("i32", 5, true)] {
        let tag = u32v(tag);
        let bad = Bool::or(&args.each_ref().map(|n| n.extract(31, 0).ne(&tag)));
        for bits in [8, 16, 32] {
            let ty = format!("{}{bits}", &carrier[..1]);
            let [x, y] = args.each_ref().map(|n| {
                let v = n.extract(31 + bits, 32);
                if signed {
                    v.sign_ext(64 - bits)
                } else {
                    v.zero_ext(64 - bits)
                }
            });
            let bound = 1u64 << (bits - u32::from(signed));
            let hi = word(bound - 1);
            let lo = word(if signed { bound.wrapping_neg() } else { 0 });
            for (name, wide) in [
                ("add", x.bvadd(&y)),
                ("sub", x.bvsub(&y)),
                ("mul", x.bvmul(&y)),
            ] {
                let expected = if signed {
                    wide.bvslt(&lo).ite(&lo, &wide.bvsgt(&hi).ite(&hi, &wide))
                } else if name == "sub" {
                    x.bvult(&y).ite(&lo, &wide)
                } else {
                    wide.bvugt(&hi).ite(&hi, &wide)
                };
                // Keep the independent unboxed clamp control. min can
                // preserve the original word, so it does not certify its tag.
                let lhs = if !signed && bits == 32 && name == "sub" {
                    "x.min(x)"
                } else {
                    "x"
                };
                let bytes = compile(
                    &format!("x:{carrier},y:{carrier}"),
                    carrier,
                    &format!("({lhs} as {ty}).saturating_{name}(y as {ty}) as {carrier}"),
                );
                let wrong = |m: &Module<'_>| {
                    inequivalence(
                        m.run("run", &args),
                        Outcome {
                            word: expected.extract(31, 0).concat(&tag),
                            trap: bad.clone(),
                        },
                    )
                };
                let module = Module::parse(&bytes);
                unsat(&format!("{ty} saturating_{name}"), wrong(&module));
                if !signed && bits == 32 && name == "sub" {
                    let at = unique(module.functions.iter().flat_map(|(_, body)| {
                        body.get_operators_reader()
                            .unwrap()
                            .into_iter_with_offsets()
                            .map(Result::unwrap)
                            .filter_map(|(op, i)| matches!(op, Op::I64LtS).then_some(i))
                    }));
                    let mut changed = bytes.clone();
                    assert_eq!(changed[at], 0x53);
                    changed[at] = 0x54; // unsigned comparison loses the negative difference
                    let input = witness(wrong(&Module::parse(&changed)), bad.not(), &args);
                    assert_eq!(replay(&bytes, "run", &input), 4);
                    assert_ne!(replay(&changed, "run", &input), 4);
                }
            }
        }
    }
}

// Discarding a reserved bit at an entry is a trap even if it cannot
// influence the high half. Use a 33rd bit for the independent overflow oracle.
#[test]
fn checked_payloads_keep_their_reserved_bits_and_all_arithmetic_boundaries() {
    let args = ["a", "b"].map(|n| BV::new_const(n, 64));
    let [a, b] = args.each_ref().map(|n| n.extract(63, 32).zero_ext(1));
    let bad = Bool::or(&args.each_ref().map(|n| n.extract(31, 0).ne(u32v(4))));
    for (source, exact, limit, saturates) in [
        ("x+y", a.bvadd(&b), u32::MAX, false),
        ("x-y", a.bvsub(&b), 0, false),
        ("x.saturating_add(y)", a.bvadd(&b), u32::MAX, true),
        ("x.saturating_sub(y)", a.bvsub(&b), 0, true),
    ] {
        let bytes = compile("x:u32,y:u32", "u32", source);
        let overflow = exact.extract(32, 32).ne(BV::from_u64(0, 1));
        let payload = exact.extract(31, 0);
        let result = if saturates {
            overflow.ite(&u32v(limit), &payload)
        } else {
            payload
        };
        let trap = if saturates {
            bad.clone()
        } else {
            Bool::or(&[bad.clone(), overflow.clone()])
        };
        let differs = |module: &Module<'_>| {
            inequivalence(
                module.run("run", &args),
                Outcome {
                    word: result.concat(u32v(4)),
                    trap: trap.clone(),
                },
            )
        };
        let m = Module::parse(&bytes);
        unsat(source, differs(&m));
        let ops = body(&m, m.exports["run"]);
        assert!(!ops
            .iter()
            .any(|(op, _)| matches!(op, Op::I64Shl | Op::I64ShrU | Op::I64ShrS)));
        let at = unique(ops.iter().filter_map(|(op, pc)| match (saturates, op) {
            (true, Op::I64GeU) | (false, Op::I64LtU) => Some(*pc),
            _ => None,
        }));
        // Corrupt only the signedness at the overflow decision.
        let mut damaged = bytes.clone();
        assert_eq!(damaged[at], if saturates { 0x5a } else { 0x54 });
        damaged[at] -= 1;
        let input = witness(
            differs(&Module::parse(&damaged)),
            Bool::and(&[bad.not(), overflow]),
            &args,
        );
        if saturates {
            let expected = (u64::from(limit) << 32) | 4;
            assert_eq!(replay(&bytes, "run", &input), expected);
            assert_ne!(replay(&damaged, "run", &input), expected);
        } else {
            let [x, y] = input.map(|n| (n >> 32) as u32);
            let wrapped = if source == "x+y" {
                x.wrapping_add(y)
            } else {
                x.wrapping_sub(y)
            };
            assert_eq!(
                replay(&damaged, "run", &input),
                (u64::from(wrapped) << 32) | 4
            );
        }
    }
}

// Widen by exactly one sign bit. A result fits iff its two highest
// bits agree. This oracle needs neither the operand-order trick nor the
// guest's conditional choice of endpoint.
#[test]
fn signed_tagged_arithmetic_preserves_both_limits_and_zero() {
    let args = ["left", "right"].map(|n| BV::new_const(n, 64));
    let [a, b] = args.each_ref().map(|v| v.extract(63, 32).sign_ext(1));
    let bad = Bool::or(&args.each_ref().map(|v| v.extract(31, 0).ne(u32v(5))));
    for (source, sub, saturating) in [
        ("x+y", false, false),
        ("x-y", true, false),
        ("x.saturating_add(y)", false, true),
        ("x.saturating_sub(y)", true, true),
    ] {
        let bytes = compile("x:i32,y:i32", "i32", source);
        let exact = if sub { a.bvsub(&b) } else { a.bvadd(&b) };
        let over = exact.extract(32, 32).ne(exact.extract(31, 31));
        let below = exact.bvslt(BV::from_i64(i32::MIN as i64, 33));
        let edge = below.ite(&u32v(i32::MIN as u32), &u32v(i32::MAX as u32));
        let result = exact.extract(31, 0);
        let (value, trap) = if saturating {
            (over.ite(&edge, &result), bad.clone())
        } else {
            (result, Bool::or(&[bad.clone(), over.clone()]))
        };
        let differs = |m: &Module<'_>| {
            inequivalence(
                m.run("run", &args),
                Outcome {
                    word: value.concat(u32v(5)),
                    trap: trap.clone(),
                },
            )
        };
        let m = Module::parse(&bytes);
        unsat(source, differs(&m));
        let instructions = body(&m, m.exports["run"]);
        let at = unique(instructions.windows(2).filter_map(|w| match w {
            [(Op::I64LtS | Op::I64GtS, _), (Op::I32Ne, at)] => Some(*at),
            _ => None,
        }));
        // Invert only the overflow predicate. Choose an input that
        // genuinely overflows and require the damaged guest to wrap.
        let mut changed = bytes.clone();
        assert_eq!(changed[at], 0x47);
        changed[at] = 0x46;
        let case = witness(
            differs(&Module::parse(&changed)),
            Bool::and(&[bad.not(), over]),
            &args,
        );
        let [x, y] = case.map(|v| (v >> 32) as i32);
        let tagged = |v: i32| ((v as u64) << 32) | 5;
        let correct = if sub {
            x.saturating_sub(y)
        } else {
            x.saturating_add(y)
        };
        let wrapped = if sub {
            x.wrapping_sub(y)
        } else {
            x.wrapping_add(y)
        };
        assert_ne!(correct, wrapped);
        assert_eq!(replay(&changed, "run", &case), tagged(wrapped));
        if saturating {
            assert_eq!(replay(&bytes, "run", &case), tagged(correct));
        }
    }
}

// One void word is still a failing unwrap. Even when the success is
// immediately re-wrapped, malformed payloads must fail at the entry.
#[test]
fn unwrap_then_rewrap_evaluates_exactly_one_payload_guard() {
    let bytes = compile("a:Option<u32>", "Option<u32>", "Some(a.unwrap())");
    let args = [BV::new_const("a", 64)];
    let x = &args[0];
    let wrong = |m: &Module<'_>| {
        inequivalence(
            m.run("run", &args),
            Outcome {
                word: x.clone(),
                trap: x.extract(31, 0).ne(u32v(4)),
            },
        )
    };
    let m = Module::parse(&bytes);
    unsat(
        "a checked option is rewrapped without losing the absence trap",
        wrong(&m),
    );
    let ops = body(&m, m.exports["run"]);
    // A single comparison in a helper called twice would not suffice.
    assert!(!ops.iter().any(|(op, _)| matches!(op, Op::Call { .. })));
    let at = unique(
        ops.into_iter()
            .filter_map(|(op, pc)| matches!(op, Op::I64Eq).then_some(pc)),
    );
    let mut changed = bytes.clone();
    assert_eq!(changed[at], 0x51);
    changed[at] = 0x52;
    let case = witness(wrong(&Module::parse(&changed)), x.eq(word(2)), &args);
    assert_eq!(replay(&changed, "run", &case), 2);
}
