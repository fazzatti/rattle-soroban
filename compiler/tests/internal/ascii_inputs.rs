//! Only the cast from an immediate into the exact byte read by a byte
//! primitive may disappear. Other readers keep their original snapshot.
use super::*;

fn cast(op: Op, from: Ty) -> Step {
    Step::Call(Call {
        op,
        args: vec![from],
        ret: Ty::U8,
    })
}

fn fold(ty: Ty) -> Step {
    Step::Call(Call {
        op: Op::Bits(BitOp::Ascii(AsciiOp::ToLower)),
        args: vec![ty],
        ret: Ty::U8,
    })
}

fn eq(a: Ty, b: Ty) -> Step {
    Step::Call(Call {
        op: Op::Bits(BitOp::Ascii(AsciiOp::EqualIgnoreCase)),
        args: vec![a, b],
        ret: Ty::Bool,
    })
}

fn run(mut code: Code) -> Code {
    let types = [Ty::I32, Ty::U32, Ty::U8, Ty::U8];
    let (mut writes, mut reads) = ([0; 4], [0; 4]);
    assert!(count(&code, &mut writes, &mut reads));
    rewrite(&mut code, &types, &reads, &mut writes, 2);
    let mut after = [0; 4];
    assert!(count(&code, &mut after, &mut [0; 4]));
    assert_eq!(after, writes);
    code
}

#[test]
fn direct_and_saved_bytes_use_the_original_word_in_order() {
    use Ty::{I32, U32, U8};
    let s = cast(Op::IntCast, I32);
    let u = cast(Op::IntCast, U32);
    for code in [
        vec![Get(0), s.clone(), Get(1), u.clone(), eq(U8, U8)],
        vec![
            Get(0),
            s.clone(),
            Set(2),
            Get(1),
            u.clone(),
            Set(3),
            Get(2),
            Get(3),
            eq(U8, U8),
        ],
        vec![
            Get(0),
            s.clone(),
            Set(2),
            Get(2),
            Get(1),
            u.clone(),
            eq(U8, U8),
        ],
    ] {
        assert_eq!(run(code), [Get(0), Get(1), eq(I32, U32)]);
    }
    assert_eq!(
        run(vec![Get(0), s, Set(2), Get(2), fold(U8), Set(2), Get(2)]),
        [Get(0), fold(I32), Set(2), Get(2)]
    );
}

#[test]
fn checked_casts_nonlocal_words_and_live_copies_are_not_bypassed() {
    use Ty::{I32, U32, U8};
    let u = cast(Op::IntCast, U32);
    for code in [
        vec![Get(0), cast(Op::Convert, I32), fold(U8)],
        vec![Get(0), cast(Op::IntCast, Ty::U64), fold(U8)],
        vec![Get(0), cast(Op::Convert, I32), Set(2), Get(2), fold(U8)],
        vec![Get(0), u.clone(), Set(2), Get(2), fold(U8)],
        vec![Get(1), u.clone(), Set(2), Get(2), Get(2), eq(U8, U8)],
        vec![
            Get(1),
            u.clone(),
            Set(2),
            Get(2),
            fold(U8),
            Step::Drop,
            Get(2),
        ],
        vec![Get(1), u.clone(), Set(2), Get(0), Set(1), Get(2), fold(U8)],
        vec![
            Get(1),
            u.clone(),
            Set(2),
            Get(0),
            cast(Op::IntCast, I32),
            Set(2),
            Get(2),
            fold(U8),
        ],
        vec![Get(1), u.clone(), Set(3), Get(2), fold(U8)],
        vec![Get(1), u.clone(), Set(2), Get(2), fold(I32)],
        vec![Get(1), u, Set(2), Get(2), Step::Drop],
        vec![fold(U8)],
    ] {
        assert_eq!(run(code.clone()), code);
    }
}
