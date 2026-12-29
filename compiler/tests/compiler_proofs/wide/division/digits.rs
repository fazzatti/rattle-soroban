//! Check one emitted native digit at arbitrary loop state. Replace only
//! div_u and rem_u with observations of their exact arguments and arbitrary
//! responses. The integer lemma then instantiates those responses with the
//! unsigned quotient and remainder guaranteed by Wasm.
use super::*;
use wasm_encoder::{self as w, ValType::I64};
use z3::ast::Int;

pub(super) struct Step {
    body: Range<usize>,
    divide: usize,
    remainder: usize,
    shift: usize,
}

impl Step {
    pub(super) fn read(ops: &[(Op<'_>, usize)]) -> Self {
        let ((back, end), body) = ops.split_last().unwrap();
        assert!(matches!(back, Op::BrIf { relative_depth: 0 }));
        let mut divide = None;
        let mut remainder = None;
        let mut shift = None;
        for (op, pc) in body {
            match op {
                Op::I64DivU => assert!(divide.replace(*pc).is_none()),
                Op::I64RemU => assert!(remainder.replace(*pc).is_none()),
                Op::I64ShrU => assert!(shift.replace(*pc).is_none()),
                Op::LocalGet { local_index } => {
                    assert!(matches!(*local_index, Q_LO | R_LO | D_LO | LEFT | WIDTH))
                }
                Op::LocalSet { local_index } | Op::LocalTee { local_index } => {
                    assert!(matches!(*local_index, Q_LO | R_LO | LEFT | WIDTH))
                }
                Op::I64Const { .. }
                | Op::I64Clz
                | Op::I64LtU
                | Op::Select
                | Op::I64Shl
                | Op::I64Sub
                | Op::I64Or
                | Op::I32WrapI64 => {}
                _ => panic!("unexpected division digit instruction {op:?}"),
            }
        }
        let divide = divide.unwrap();
        let remainder = remainder.unwrap();
        assert!(divide < remainder);
        Self {
            body: body[0].1..*end,
            divide,
            remainder,
            shift: shift.unwrap(),
        }
    }

    fn difference(&self, bytes: &[u8]) -> Bool {
        let inputs = (0..=WIDTH)
            .map(|i| BV::new_const(format!("digit_local{i}"), 64))
            .collect::<Vec<_>>();
        let [q, r, d, left] = [Q_LO, R_LO, D_LO, LEFT].map(|i| &inputs[i as usize]);
        let mut m = w::Module::new();
        let mut types = w::TypeSection::new();
        types.ty().function([I64; 2], [I64]);
        types.ty().function([I64], [I64]);
        types.ty().function(vec![I64; inputs.len()], [I64]);
        m.section(&types);
        let mut imports = w::ImportSection::new();
        imports.import("digit", "operand", w::EntityType::Function(0));
        imports.import("digit", "local", w::EntityType::Function(1));
        m.section(&imports);
        m.section(w::FunctionSection::new().function(2));
        m.section(w::ExportSection::new().export("step", w::ExportKind::Func, 2));
        let mut body = w::Function::new([]);
        let mut start = self.body.start;
        for pc in [self.divide, self.remainder] {
            body.raw(bytes[start..pc].iter().copied());
            body.instruction(&I::Call(0));
            start = pc + 1;
        }
        body.raw(bytes[start..self.body.end].iter().copied());
        // Removing br_if leaves the actual back-edge operand on the stack.
        body.instruction(&I::I64ExtendI32U);
        let digit = BV::new_const("quotient_digit", 64);
        let rest = BV::new_const("native_remainder", 64);
        let mut replies = Vec::from([digit.clone(), rest.clone()].map(|word| Reply {
            import: 0,
            word,
            trap: Bool::from_bool(false),
        }));
        for slot in [WIDTH, LEFT, Q_LO, R_LO] {
            body.instruction(&I::LocalGet(slot))
                .instruction(&I::Call(1))
                .instruction(&I::Drop);
            replies.push(Reply {
                import: 1,
                word: word(0),
                trap: Bool::from_bool(false),
            });
        }
        body.instruction(&I::End);
        m.section(w::CodeSection::new().function(&body));
        let (edge, events) = Module::with_imports(
            &m.finish(),
            &[("digit", "operand", 2), ("digit", "local", 1)],
        )
        .scripted("step", &inputs, &replies);
        let [div, rem, w, n, lo, hi] = &events[..] else {
            unreachable!()
        };
        let width = &w.args[0];
        let next = left.bvsub(width);
        // Extract the *whole* prefix at double width. In particular, a
        // masked shift or lost high bit cannot match this observation.
        let prefix = r.concat(q).bvlshr(word(64).bvsub(width).zero_ext(64));
        let mut wrong = vec![
            edge.trap,
            width.eq(word(0)),
            width.bvuge(word(64)),
            width.bvugt(left),
            // When more digits remain, this digit filled the native word.
            Bool::and(&[width.bvult(left), prefix.bvult(word(1 << 63).zero_ext(64))]),
            n.args[0].ne(&next),
            edge.word.ne(&next),
            lo.args[0].ne(q.bvshl(width).bvor(&digit)),
            hi.args[0].ne(&rest),
        ];
        for event in [div, rem] {
            wrong.push(event.args[0].zero_ext(64).ne(&prefix));
            wrong.push(event.args[1].ne(d));
        }
        wrong.extend(events.iter().map(|event| event.enabled.not()));
        Bool::and(&[
            r.bvult(d),
            d.bvult(word(1 << 63)),
            left.bvuge(word(1)),
            left.bvule(word(64)),
            // Carry zero initially goes directly to native division.
            // After the first digit, zero is a valid remainder.
            left.eq(word(64)).implies(r.ne(word(0))),
            Bool::or(&wrong),
        ])
    }
}

#[test]
fn each_digit_divides_the_maximal_safe_prefix_and_makes_progress() {
    let f = FORMATS[2];
    let bytes = f.bytes("x / y");
    let k = Kernel::read(&bytes);
    bitvector_unsat(
        "native digit operands, state update and strict progress",
        k.digit.difference(&bytes),
    );
    let mut changed = bytes.clone();
    changed[k.digit.shift] = 0x87; // i64.shr_s replicates a high dividend bit.
    Validator::new().validate_all(&changed).unwrap();
    assert_eq!(
        solver_for(k.digit.difference(&changed)).check(),
        SatResult::Sat
    );
    let a = 5u128 << 63;
    let expected = replay::Answer::Value(a / 3);
    assert_eq!(replay::guest(f, &bytes)(a, 3), expected);
    assert_ne!(replay::guest(f, &changed)(a, 3), expected);
}

#[test]
fn native_results_extend_the_quotient_without_overwriting_the_suffix() {
    // The incoming prefix is q*d + r. Appending x in radix b = 2^width
    // produces r*b+x as the next native dividend. Use the Euclidean
    // defining equations for its quotient digit y and remainder t.
    let [q, d, r, b, x, y, t] = ["q", "d", "r", "b", "x", "y", "t"].map(Int::new_const);
    let numerator = &r * &b + &x;
    let prefix = (&q * &d + &r) * &b + &x;
    unsat(
        "native quotient fits the consumed digit and preserves the division identity",
        Bool::and(&[
            d.gt(0),
            b.ge(2),
            r.ge(0),
            r.lt(&d),
            x.ge(0),
            x.lt(&b),
            y.ge(0),
            t.ge(0),
            t.lt(&d),
            numerator.eq(&y * &d + &t),
            Bool::or(&[y.ge(&b), prefix.ne((&q * &b + &y) * &d + &t)]),
        ]),
    );

    // The register is a window over the unread dividend followed by
    // quotient bits already produced. The full width at exit is 2^64,
    // so retain a 65th bit for the final length bound.
    let [raw, previous, digit, left, width] =
        ["raw", "previous", "digit", "left", "width"].map(|s| BV::new_const(s, 64));
    let used = word(64).bvsub(&left);
    let next = used.bvadd(&width);
    let base = word(1).bvshl(&width);
    let window = raw.bvshl(&used).bvor(&previous);
    let fetched = window.bvlshr(word(64).bvsub(&width));
    let wanted = raw.bvlshr(left.bvsub(&width)).bvand(base.bvsub(word(1)));
    let updated = window.bvshl(&width).bvor(&digit);
    let exact = previous
        .zero_ext(1)
        .bvshl(width.zero_ext(1))
        .bvadd(digit.zero_ext(1));
    let low = exact.extract(63, 0);
    bitvector_unsat(
        "variable-width digit preserves every unread dividend bit and emitted quotient bit",
        Bool::and(&[
            left.bvule(word(64)),
            width.bvuge(word(1)),
            width.bvult(word(64)),
            width.bvule(&left),
            previous.bvult(word(1).bvshl(&used)),
            digit.bvult(&base),
            Bool::or(&[
                fetched.ne(&wanted),
                exact.bvuge(word(1).zero_ext(1).bvshl(next.zero_ext(1))),
                updated.ne(raw.bvshl(&next).bvor(&low)),
                Bool::and(&[width.eq(&left), updated.ne(&low)]),
            ]),
        ]),
    );
}
