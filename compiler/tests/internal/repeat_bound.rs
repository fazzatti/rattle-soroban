use super::*;

fn limits(code: &[Step], found: &mut Vec<u32>) {
    for s in code {
        match s {
            Step::Bounded(a, b, n) => {
                found.push(*n);
                limits(a, found);
                limits(b, found);
            }
            Step::If(a, b) | Step::While(a, b) => {
                limits(a, found);
                limits(b, found);
            }
            Step::Block(b) => limits(b, found),
            _ => {}
        }
    }
}

#[test]
fn local_repetition_uses_the_typed_upper_bound_for_every_doubling() {
    let p = crate::soroban::build(include_str!("../parity/assembly/contract.rt")).unwrap();
    let f = p.methods.iter().find(|m| m.name == "copies").unwrap();
    let mut counts = vec![];
    limits(&f.code, &mut counts);
    assert_eq!(counts, [2]);
}

#[test]
fn only_exact_unsigned_words_can_shorten_the_loop() {
    use crate::soroban::Call as IrCall;
    let call = |op, args, ret| Step::Call(IrCall { op, args, ret });
    let op = |s: &str| call(Op::Arithmetic(s.into()), vec![Ty::U32, Ty::U32], Ty::U32);
    let value = |n: u32| call(Op::Literal(n.to_string()), vec![], Ty::U32);
    let cast = |t| call(Op::Convert, vec![t], Ty::U32);
    assert_eq!(repeat_bound(&[value(6)]), Some(6));
    assert_eq!(
        repeat_bound(&[
            Step::Get(0),
            value(7),
            op("&"),
            value(2),
            op("+"),
            cast(Ty::U32)
        ]),
        Some(9)
    );
    assert_eq!(
        repeat_bound(&[Step::Get(0), value(5), op("%"), value(1), op("+")]),
        Some(5)
    );
    for code in [
        vec![Step::Get(0)],
        vec![Step::Get(0), cast(Ty::I32)],
        vec![Step::Get(0), value(2), op("-")],
        vec![Step::Get(0), value(0), op("%")],
        vec![Step::Get(0), value(u32::MAX), op("&"), value(1), op("+")],
        vec![Step::Get(0), Step::Get(1), op("%")],
        vec![value(1), op("%")],
        vec![Step::Get(0), value(1), cast(Ty::U32), op("%")],
        vec![call(Op::Literal("-1".into()), vec![], Ty::I32)],
    ] {
        assert_eq!(repeat_bound(&code), None, "{code:?}");
    }
}
