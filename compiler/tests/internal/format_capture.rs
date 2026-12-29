//! The observation can move through local aliases, never a changed value,
//! an effect or an operand that would then be evaluated twice.
use super::*;

fn observation(input: u32, output: u32) -> Code {
    let ty = Ty::Named("ContractContext".into());
    vec![
        Step::Get(input),
        Step::Call(Call {
            op: Op::Render(Render::AuthArgs(ty.clone())),
            args: vec![ty],
            ret: Ty::OwnedText,
        }),
        Step::Set(output),
    ]
}

fn decode(input: u32, target: u32, op: Op) -> Code {
    let ty = Ty::Named("ContractContext".into());
    vec![
        Step::Get(input),
        Step::Call(Call {
            args: if op == Op::Check {
                vec![ty.clone()]
            } else {
                vec![Ty::Val]
            },
            op,
            ret: ty,
        }),
        Step::Set(target),
    ]
}

fn batch(input: u32, output: u32) -> Code {
    let ty = Ty::Named("ContractContext".into());
    let auth = DebugField::Arguments {
        order: 0,
        ty: ty.clone(),
    };
    vec![
        Step::Get(input),
        Step::Get(4),
        Step::Get(input),
        Step::Call(Call {
            op: Op::Render(Render::AuthLists(vec![
                auth.clone(),
                DebugField::List,
                auth,
            ])),
            args: vec![ty.clone(), Ty::Vec(Box::new(Ty::Val)), ty],
            ret: Ty::Vec(Box::new(Ty::Bytes)),
        }),
        Step::Set(output),
    ]
}

#[test]
fn batches_never_hoist_over_an_effect_or_a_different_conversion() {
    for prefix in [
        vec![Step::Invoke("read".into())],
        vec![Step::Get(2), Step::Set(3), Step::Get(1), Step::Set(3)],
        decode(0, 3, Op::Convert),
        decode(0, 4, Op::Check),
        decode(0, 1, Op::Representation),
        decode(6, 1, Op::Convert),
        decode(0, 6, Op::Convert),
    ] {
        let mut code = decode(0, 1, Op::Convert);
        code.extend(prefix);
        code.extend(batch(1, 6));
        let original = code.clone();
        capture_arguments(&mut code);
        assert_eq!(code, original);
    }
    let mut code = decode(0, 1, Op::Convert);
    let mut call = batch(1, 6);
    call[1] = Step::Invoke("new_list".into());
    code.extend(call);
    let original = code.clone();
    capture_arguments(&mut code);
    assert_eq!(code, original);
}

#[test]
fn checked_aliases_keep_a_single_read_only_decode() {
    let mut bindings = decode(0, 1, Op::Check);
    bindings.extend([Step::Get(1), Step::Set(2)]);
    let mut code = bindings.clone();
    code.extend(batch(2, 6));
    capture_arguments(&mut code);
    assert_eq!(&code[..3], &[Step::Get(0), Step::Get(4), Step::Get(0)]);
    assert_eq!(&code[5..], bindings.as_slice());
    let once = code.clone();
    capture_arguments(&mut code);
    assert_eq!(code, once);
}

#[test]
fn snapshots_preserve_every_decode_binding_and_use_the_original_operand() {
    for op in [Op::Check, Op::Convert] {
        for n in 0..12 {
            let mut original = decode(0, 1, op.clone());
            for i in 1..=n {
                original.extend([Step::Get(i), Step::Set(i + 1)]);
            }
            let mut code = original.clone();
            code.extend(observation(n + 1, 19));
            capture_arguments(&mut code);
            let mut expected = observation(0, 19);
            if op == Op::Convert {
                let Step::Call(call) = &mut expected[1] else {
                    unreachable!()
                };
                call.args = vec![Ty::Val];
            }
            expected.extend(original);
            assert_eq!(code, expected);
            capture_arguments(&mut code);
            assert_eq!(code, expected);
        }
    }
}

#[test]
fn snapshots_stop_at_effects_unrelated_slots_and_aliases() {
    let checked = decode(0, 1, Op::Convert);
    let mut consume = observation(1, 2);
    for prefix in [
        vec![
            Step::Invoke("read".into()),
            checked[1].clone(),
            Step::Set(1),
        ],
        vec![Step::Get(0), Step::Invoke("other".into()), Step::Set(1)],
        vec![Step::Get(0), Step::Drop],
        decode(0, 4, Op::Check),
        decode(2, 1, Op::Convert),
        decode(0, 1, Op::Representation),
        vec![Step::Get(2), Step::Set(1), Step::Get(1), Step::Set(2)],
    ] {
        let mut code = prefix;
        code.extend(consume.clone());
        let original = code.clone();
        capture_arguments(&mut code);
        assert_eq!(code, original);
    }
    consume[2] = Step::Set(1);
    let mut code = checked;
    code.extend(consume);
    let original = code.clone();
    capture_arguments(&mut code);
    assert_eq!(code, original);
}
