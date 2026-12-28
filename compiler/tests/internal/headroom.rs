use super::*;

#[path = "../compiler_proofs/wide/headroom/contract.rs"]
mod contract;
#[path = "headroom/tagged.rs"]
mod tagged;

fn sequence() -> Code {
    let mut steps = vec![
        Step::Call(Call {
            op: Op::Literal(i128::MAX.to_string()),
            args: vec![],
            ret: Ty::I128,
        }),
        Step::Get(7),
    ];
    for (op, ret) in [("-", Ty::I128), ("<=", Ty::Bool)] {
        steps.push(Step::Call(Call {
            op: Op::Arithmetic(op.into()),
            args: vec![Ty::I128; 2],
            ret,
        }));
    }
    steps
}

#[test]
fn only_a_checked_signed_maximum_minus_one_local_can_fold() {
    let mut space = linear::Space::default();
    let code = sequence();
    let (test, slot) = detect(&code, &space).unwrap();
    let mut lifted = vec![Step::Get(slot)];
    let last = test.restore(&mut lifted, false, false).unwrap().clone();
    lifted.push(Step::Call(last));
    assert_eq!(lifted, code);
    for (address, predicate) in [(true, false), (false, true)] {
        assert!(test
            .restore(&mut vec![Step::Get(slot)], address, predicate)
            .is_err());
    }
    assert!(test.restore(&mut vec![Step::Drop], false, false).is_err());
    assert!(detect(&code[..3], &space).is_none());
    for (i, op) in [
        (0, Op::Literal((i128::MAX - 1).to_string())),
        (2, Op::Arithmetic("wrapping_sub".into())),
        (2, Op::Arithmetic("saturating_sub".into())),
        (2, Op::Arithmetic(">>".into())),
        (2, Op::Optional(Optional::Arithmetic("-".into()))),
        (3, Op::Arithmetic("<".into())),
        (3, Op::Arithmetic(">=".into())),
    ] {
        let mut other = code.clone();
        let Step::Call(call) = &mut other[i] else {
            unreachable!()
        };
        call.op = op;
        assert!(detect(&other, &space).is_none());
    }
    for i in [0, 2, 3] {
        let mut other = code.clone();
        let Step::Call(call) = &mut other[i] else {
            unreachable!()
        };
        call.ret = Ty::U128;
        assert!(detect(&other, &space).is_none());
        let mut other = code.clone();
        let Step::Call(call) = &mut other[i] else {
            unreachable!()
        };
        call.args = vec![Ty::U128, Ty::U128];
        assert!(detect(&other, &space).is_none());
    }
    let mut intervening = code.clone();
    intervening.insert(1, Step::Set(slot));
    assert!(detect(&intervening, &space).is_none());
    space.observes_handles = true;
    assert!(detect(&code, &space).is_none());
}

#[test]
fn compact_loop_guards_keep_the_whole_bound_even_with_an_unrelated_comparison() {
    let space = linear::Space::default();
    let mut layout = Layout::default();
    let mut guard = vec![Step::Get(1)];
    guard.extend(sequence());
    layout.collect(&guard, &space);
    assert!(layout.guard_comparison(&guard, &space).is_none());
    let plain = vec![Step::Get(1), Step::Get(7), guard.last().unwrap().clone()];
    layout.collect(&plain, &space);
    assert!(layout.guard_comparison(&plain, &space).is_some());
    assert!(layout.guard_comparison(&guard, &space).is_none());
}

#[test]
fn sharing_and_relocating_a_copied_operand_restore_both_original_comparisons() {
    let mut p = crate::soroban::build(
        r"#![dialect(Rust)]
#![soroban]
#[contract] pub fn fits(a:i128,b:i128)->(bool,bool) {
    let amount=b; (a <= i128::MAX - amount, b <= i128::MAX - a)
}",
    )
    .unwrap();
    let original = p.methods[0].code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    let id = layout
        .helpers
        .iter()
        .position(|h| matches!(h, Helper::Headroom(_)))
        .unwrap();
    assert_eq!(layout.uses[id], 2);
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original);
}

#[test]
fn observing_object_numbers_in_the_caller_retains_the_boxed_limit_and_difference() {
    let p = crate::soroban::build(
        r"#![no_std]
        use soroban_sdk::{contract,contractimpl,Bytes,Env};
        fn fits(a:i128,b:i128)->bool { a <= i128::MAX - b }
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn observed(e:Env,a:i128,b:i128)->(bool,u64) {
                let before=Bytes::new(&e).to_val().get_payload();
                let ok=fits(a,b);
                (ok,Bytes::new(&e).to_val().get_payload()-before)
            }
        }",
    )
    .unwrap();
    let (_, layout) = encode(&p).unwrap();
    assert!(!layout
        .helpers
        .iter()
        .any(|h| matches!(h, Helper::Headroom(_))));
    for step in &sequence()[2..] {
        let Step::Call(c) = step else { unreachable!() };
        assert!(layout.helpers.contains(&Helper::Typed(c.clone())));
    }
}
