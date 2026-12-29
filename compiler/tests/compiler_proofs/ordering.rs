//! Protocol 30 SymbolSmall orders the decoded character sequence. In
//! particular the code for '_' is 1 and padding is not a character.
use super::*;
use wasm::Reply;

// A zero padding code is the terminator. Check independently that the
// unsigned weights preserve both order and equality of the SDK's ASCII
// table for every possible pair of codes.
fn digit(n: u8) -> BV {
    BV::from_u64(n.into(), 6)
}
fn weight(c: &BV) -> BV {
    c.eq(digit(0)).ite(
        &digit(0),
        &c.eq(digit(1))
            .ite(&digit(37), &c.bvule(digit(37)).ite(&c.bvsub(digit(1)), c)),
    )
}
fn ascii(c: &BV) -> BV {
    b"_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
        .iter()
        .enumerate()
        .fold(word(0), |previous, (i, byte)| {
            c.eq(digit((i + 1) as u8))
                .ite(&word((*byte).into()), &previous)
        })
}
#[test]
fn all_symbol_weights_have_the_same_order_as_decoded_characters() {
    let x = BV::new_const("left_code", 6);
    let y = BV::new_const("right_code", 6);
    let (a, b) = (ascii(&x), ascii(&y));
    let (m, n) = (weight(&x), weight(&y));
    unsat(
        "Symbol ASCII weights",
        Bool::or(&[a.bvult(&b).xor(m.bvult(&n)), a.eq(&b).xor(m.eq(&n))]),
    );
    unsat(
        "Symbol ranks preserve and reflect equality, including padding",
        Bool::or(&[m.eq(&n).xor(x.eq(&y)), m.eq(digit(0)).xor(x.eq(digit(0)))]),
    );
    // Unsigned order of these words is exactly the order of the first
    // unequal digit. Right padding sorts proper prefixes first.
    let a = BV::new_const("first_key", 54);
    let b = BV::new_const("second_key", 54);
    let mut less = Bool::from_bool(false);
    for i in 0..9 {
        let x = a.extract(6 * i + 5, 6 * i);
        let y = b.extract(6 * i + 5, 6 * i);
        less = x.eq(&y).ite(&less, &x.bvult(&y));
    }
    unsat("Symbol first different position", less.xor(a.bvult(&b)));
}

// The digit theorem proves that equality of two sequences of codes
// is equivalent to equality of their ranked forms. Concatenation of
// equal-width fields is injective, including right padding.
fn text(x: &BV, ordered: bool) -> BV {
    let mut prefix = BV::from_u64(0, 54);
    for i in 0..9 {
        let c = x.extract(13 + i * 6, 8 + i * 6);
        let field = if ordered { weight(&c) } else { c.clone() };
        prefix = c
            .eq(digit(0))
            .ite(&prefix, &field.concat(prefix.extract(53, 6)));
    }
    prefix
}

fn compare(op: &str, bytes: &[u8]) -> Bool {
    let module = Module::with_imports(bytes, &[("x", "0", 2)]);
    let a = BV::new_const("first", 64);
    let b = BV::new_const("second", 64);
    let small = |x: &BV| x.extract(7, 0).eq(BV::from_u64(14, 8));
    let valid = |x: &BV| Bool::or(&[small(x), x.extract(31, 0).eq(u32v(74))]);
    let wire = |x: &BV| small(x).implies(x.extract(63, 62).eq(BV::from_u64(0, 2)));
    let both = Bool::and(&[valid(&a), valid(&b)]);
    let inline = Bool::and(&[small(&a), small(&b)]);
    let host = Bool::and(&[both.clone(), inline.not()]);
    let fail = Bool::new_const("comparison_traps");
    let response = BV::new_const("comparison_reply", 64);
    let args = [a.clone(), b.clone()];
    let (out, events) = module.scripted(
        "run",
        &args,
        &[Reply {
            import: 0,
            word: response.clone(),
            trap: fail.clone(),
        }],
    );
    let ordered = matches!(op, "<" | ">=");
    let (x, y) = (text(&a, ordered), text(&b, ordered));
    let (local, external) = match op {
        "<" => (x.bvult(&y), response.bvslt(word(0))),
        "==" => (x.eq(&y), response.eq(word(0))),
        "!=" => (x.ne(&y), response.ne(word(0))),
        ">=" => (x.bvuge(&y), response.bvsge(word(0))),
        _ => unreachable!(),
    };
    let expected = Outcome {
        trap: Bool::or(&[both.not(), Bool::and(&[host.clone(), fail])]),
        word: flag(inline.ite(&local, &external), 64),
    };
    assert_eq!(events.len(), 1);
    Bool::and(&[
        wire(&a),
        wire(&b),
        Bool::or(&[
            ledger::mismatch(&events[0], &host, &args),
            inequivalence(out, expected),
        ]),
    ])
}

#[test]
fn order_uses_lexicographic_ascii_or_the_host_comparison() {
    for op in ["<", "==", "!=", ">="] {
        let bytes = compile("a:Symbol,b:Symbol", "bool", &format!("a{op}b"));
        unsat(
            &format!("Symbol {op} for both representations"),
            compare(op, &bytes),
        );
    }
}

#[test]
fn symbol_equality_preserves_zero_groups_without_reweighting_the_digits() {
    use wasmparser::{Operator, Parser, Payload};
    for op in ["==", "!="] {
        let mut bytes = compile("a:Symbol,b:Symbol", "bool", &format!("a{op}b"));
        let mut masks = vec![];
        for item in Parser::new(0).parse_all(&bytes) {
            if let Payload::CodeSectionEntry(body) = item.unwrap() {
                for instruction in body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                {
                    let (instruction, offset) = instruction.unwrap();
                    assert!(!matches!(instruction, Operator::I64Const { value: 37 }));
                    if matches!(instruction, Operator::I64Const { value: 63 }) {
                        masks.push(offset + 1);
                    }
                }
            }
        }
        // Dropping even one digit bit on one side must be detectable.
        assert_eq!(masks.len(), 2);
        assert_eq!(bytes[masks[0]], 63);
        bytes[masks[0]] = 62;
        assert_eq!(solver_for(compare(op, &bytes)).check(), SatResult::Sat);
    }
}

#[test]
fn the_original_code_weight_for_underscore_is_observably_wrong() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = compile("a:Symbol,b:Symbol", "bool", "a<b");
    let mut offsets = vec![];
    for item in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I64Const { value: 37 }, offset) = op.unwrap() {
                    offsets.push(offset + 1);
                }
            }
        }
    }
    assert_eq!(offsets.len(), 2);
    for i in offsets {
        assert_eq!(bytes[i], 37);
        bytes[i] = 1;
    }
    assert_eq!(solver_for(compare("<", &bytes)).check(), SatResult::Sat);
}
