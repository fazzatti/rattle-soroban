//! Check the complete typed capture region, including aliases which look
//! like a legitimate copy locally but are used again on another path.
use super::*;

fn method() -> Method {
    let row = Ty::Array(Box::new(Ty::U32), 2);
    let vector = Ty::Vec(Box::new(Ty::U32));
    let create = Step::Call(Call {
        op: Op::Pack(vec![]),
        args: vec![Ty::U32; 2],
        ret: vector.clone(),
    });
    let view = |from: &Ty, to: &Ty| {
        Step::Call(Call {
            op: Op::Representation,
            args: vec![from.clone()],
            ret: to.clone(),
        })
    };
    Method {
        name: "capture".into(),
        locals: vec![
            Ty::U32,
            Ty::U32,
            vector.clone(),
            row.clone(),
            vector.clone(),
        ],
        code: vec![
            Step::Get(0),
            Step::Get(1),
            create,
            view(&vector, &row),
            Step::Set(3),
            Step::Get(3),
            view(&row, &vector),
            Step::Set(4),
            Step::Get(2),
            Step::Get(4),
            Step::Call(Call {
                op: Op::ExtendSlice,
                args: vec![vector.clone(); 2],
                ret: vector,
            }),
        ],
        rules: vec![],
        iteration: None,
        sum_source: None,
    }
}

#[test]
fn captures_feed_the_original_destination_once_in_source_order() {
    let mut m = method();
    lower(&mut m, 3, &Copies::new());
    assert_eq!(
        &m.code[..5],
        &[
            Step::Get(0),
            Step::Get(1),
            Step::Set(6),
            Step::Set(5),
            Step::Get(2)
        ]
    );
    for (seq, i) in m.code[5..].chunks_exact(3).zip(5..=6) {
        assert_eq!(seq[0], Step::Get(i));
        assert!(matches!(&seq[1],Step::Call(c) if c.op==Op::Convert && c.ret==Ty::Val));
        assert!(
            matches!(&seq[2],Step::Call(c) if matches!(&c.op,Op::Host(id) if id=="vec_push_back"))
        );
    }
    assert_eq!(m.code.len(), 11);
}

fn unchanged(mut method: Method) {
    let before = method.clone();
    lower(&mut method, 3, &Copies::new());
    assert_eq!(method.locals, before.locals);
    assert_eq!(method.code, before.code);
}

#[test]
fn each_fresh_vector_rebuilds_from_the_original_operands() {
    let mut m = method();
    let row = m.locals[3].clone();
    let pack = m.code[2].clone();
    let view = m.code[3].clone();
    let expose = m.code[6].clone();
    let fresh = Step::Call(Call {
        op: Op::FreshVector,
        args: vec![row.clone()],
        ret: row,
    });
    m.code.truncate(5);
    m.code.extend([
        Step::Get(3),
        fresh.clone(),
        expose.clone(),
        Step::Set(4),
        // Reassign a source after the first constructor. The second
        // allocation must still use the saved value.
        Step::Get(1),
        Step::Set(0),
        Step::Get(3),
        fresh,
        expose.clone(),
    ]);
    // One incompatible read must preserve the entire original region.
    for bad_input in [true, false] {
        let mut invalid = m.clone();
        let [.., Step::Call(copy), _] = invalid.code.as_mut_slice() else {
            unreachable!()
        };
        let short = Ty::Array(Box::new(Ty::U32), 1);
        if bad_input {
            copy.args[0] = short;
        } else {
            copy.ret = short;
        }
        unchanged(invalid);
    }
    let mut locals = m.locals.clone();
    locals.extend([Ty::U32, Ty::U32]);
    lower(&mut m, 3, &Copies::new());
    assert_eq!(m.locals, locals);
    let rebuild = [Step::Get(5), Step::Get(6), pack, view, expose];
    let mut expected = vec![Step::Get(0), Step::Get(1), Step::Set(6), Step::Set(5)];
    expected.extend(rebuild.clone());
    expected.extend([Step::Set(4), Step::Get(1), Step::Set(0)]);
    expected.extend(rebuild);
    assert_eq!(m.code, expected);
}

#[test]
fn fresh_byte_copies_rematerialize_only_exact_literal_rows() {
    for bytes in [Ty::Bytes, Ty::BytesN(2)] {
        let mut m = method();
        let row = Ty::Array(Box::new(Ty::U8), 2);
        m.locals[3] = row.clone();
        let literal = Step::Call(Call {
            op: Op::Data(vec![2, 7]),
            args: vec![],
            ret: bytes.clone(),
        });
        let view = Step::Call(Call {
            op: Op::Representation,
            args: vec![bytes],
            ret: row.clone(),
        });
        let fresh = Step::Call(Call {
            op: Op::FreshBytes,
            args: vec![row.clone()],
            ret: row,
        });
        m.code = vec![
            literal.clone(),
            view.clone(),
            Step::Set(3),
            Step::Get(3),
            fresh.clone(),
            Step::Drop,
            Step::Get(3),
            fresh,
        ];
        let mut short = m.clone();
        let Step::Call(data) = &mut short.code[0] else {
            unreachable!()
        };
        data.op = Op::Data(vec![2]);
        unchanged(short);
        let locals = m.locals.clone();
        lower(&mut m, 3, &Copies::new());
        assert_eq!(m.locals, locals);
        assert_eq!(
            m.code,
            [literal.clone(), view.clone(), Step::Drop, literal, view]
        );
    }
}

#[test]
fn captures_never_replace_escaped_or_reassigned_arrays() {
    for use_site in [
        Step::Get(3),
        Step::Set(3),
        Step::Block(vec![Step::Get(3)]),
        Step::If(vec![], vec![Step::Get(4)]),
        Step::While(vec![Step::Get(4)], vec![]),
        Step::Bounded(vec![], vec![Step::Set(3)], 2),
    ] {
        let mut m = method();
        m.code.push(use_site);
        unchanged(m)
    }
    let mut m = method();
    m.code.truncate(6);
    unchanged(m);
    let mut m = method();
    m.code.truncate(6);
    let row = m.locals[3].clone();
    m.code.push(Step::Call(Call {
        op: Op::FreshBytes,
        args: vec![row.clone()],
        ret: row,
    }));
    unchanged(m);
    let mut fixed = method();
    let Step::Call(pack) = &mut fixed.code[2] else {
        unreachable!()
    };
    pack.args[0] = Ty::I32;
    unchanged(fixed);
    for wrong in [Ty::Bytes, Ty::BytesN(2), Ty::Vec(Box::new(Ty::I32))] {
        let mut m = method();
        let Step::Call(pack) = &mut m.code[2] else {
            unreachable!()
        };
        pack.ret = wrong.clone();
        let Step::Call(view) = &mut m.code[3] else {
            unreachable!()
        };
        view.args[0] = wrong;
        unchanged(m);
    }
    for seed in [
        Step::Get(1),
        Step::Invoke("source".into()),
        Step::Call(Call {
            op: Op::Host("vec_new".into()),
            args: vec![],
            ret: Ty::U32,
        }),
    ] {
        let mut m = method();
        m.code[8] = seed;
        unchanged(m);
    }
    // A packed byte run can be copied into Bytes, never treated as
    // a vector of Val words, even below a matching nominal cast.
    let mut bytes = method();
    bytes.locals[3] = Ty::Array(Box::new(Ty::U8), 2);
    let Step::Call(pack) = &mut bytes.code[2] else {
        unreachable!()
    };
    pack.ret = Ty::Bytes;
    pack.args = vec![Ty::U8; 2];
    let Step::Call(view) = &mut bytes.code[3] else {
        unreachable!()
    };
    view.ret = bytes.locals[3].clone();
    view.args[0] = Ty::Bytes;
    unchanged(bytes);
}

// The only erased information is the capacity of this exact byte row.
// An arbitrary call with an identical signature is not transparent.
#[test]
fn byte_copies_need_a_complete_slice_and_a_certified_target() {
    let byte = Box::new(Ty::U8);
    let row = Ty::Array(byte.clone(), 2);
    let slice = Ty::Slice(byte.clone(), 2);
    let any = Ty::Slice(byte, u32::MAX);
    let rep = |input: &Ty, ret: &Ty| {
        Step::Call(Call {
            op: Op::Representation,
            args: vec![input.clone()],
            ret: ret.clone(),
        })
    };
    let mut m = method();
    m.locals[3] = row.clone();
    let literal = Step::Call(Call {
        op: Op::Data(vec![2, 7]),
        args: vec![],
        ret: Ty::BytesN(2),
    });
    m.code = vec![
        literal.clone(),
        rep(&Ty::BytesN(2), &row),
        Step::Set(3),
        Step::Get(3),
        rep(&row, &slice),
        rep(&slice, &any),
        Step::Invoke("copy".into()),
    ];
    unchanged(m.clone());
    let certified = Copies::from([("copy".to_owned(), (0, 0))]);
    // An erased slice at the end of the body escapes without a copy.
    // Conversely, a certified copy does not make its producer a literal:
    // a second representation view is outside the exact constructor set.
    let mut escaped = m.clone();
    assert_eq!(escaped.code.pop(), Some(Step::Invoke("copy".into())));
    let mut converted = m.clone();
    converted.code[1] = rep(&Ty::Bytes, &row);
    converted.code.insert(1, rep(&Ty::BytesN(2), &Ty::Bytes));
    for mut candidate in [escaped, converted] {
        let before = candidate.clone();
        lower(&mut candidate, 3, &certified);
        assert_eq!(candidate.code, before.code);
        assert_eq!(candidate.locals, before.locals);
    }
    let mut partial = m.clone();
    partial.code[4] = rep(&row, &Ty::Slice(Box::new(Ty::U8), 1));
    let before = partial.code.clone();
    lower(&mut partial, 3, &certified);
    assert_eq!(partial.code, before);
    let mut guarded = m.clone();
    // An effect-free shape is insufficient if the expression consumes
    // the slice, ends a block or passes it at the wrong position.
    for extra in [
        Step::Drop,
        Step::If(vec![], vec![]),
        Step::Set(3),
        Step::Get(0),
        rep(&any, &any),
    ] {
        guarded.code.insert(6, extra);
        let original = guarded.code.clone();
        lower(&mut guarded, 3, &certified);
        assert_eq!(guarded.code, original);
        guarded.code.remove(6);
    }
    let mut shifted = m.clone();
    let both = Copies::from([("copy".to_owned(), (1, 1))]);
    let side = [Step::Get(1), Step::Set(0), Step::Get(0)];
    shifted.code.insert(3, Step::Get(0));
    shifted.code.splice(7..7, side.clone());
    lower(&mut shifted, 3, &both);
    let mut expected = vec![Step::Get(0)];
    expected.extend(side);
    expected.extend([
        Step::Drop,
        Step::Drop,
        literal.clone(),
        rep(&Ty::BytesN(2), &Ty::Bytes),
    ]);
    assert_eq!(shifted.code, expected);
    lower(&mut m, 3, &certified);
    assert_eq!(m.code, [literal, rep(&Ty::BytesN(2), &Ty::Bytes)]);
}

#[test]
fn an_unknown_helper_can_never_authorize_forwarding() {
    let mut guest = crate::soroban::build(
        r#"#![no_std]
        fn copy(e:&Env, _before:u32, row:&[u8], _after:bool)->Bytes {
            Bytes::from_slice(e,row)
        }
        #[contract] pub struct Probe;
        #[contractimpl] impl Probe {
            pub fn read(e:Env)->Bytes {
                let row=[1u8,2];
                copy(&e,9,&row,true)
            }
        }
    "#,
    )
    .unwrap();
    let calls = byte_copies(&guest);
    assert_eq!(calls.get("copy"), Some(&(1, 1)));
    guest.defs.functions.remove("copy");
    assert!(byte_copies(&guest).is_empty());
}
