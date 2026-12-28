use super::*;

fn guard(error: bool) -> Adapter {
    let mut ops = if error {
        vec![G(0), K(255), I::I64And, K(3)]
    } else {
        vec![G(0), K(2)]
    };
    ops.extend([I::I64Eq, I::If(Block::Empty), I::Unreachable, I::End, G(0)]);
    Adapter {
        ops,
        ..Adapter::default()
    }
}

#[test]
fn both_physical_predicates_and_the_exact_carrier_are_required() {
    let option = Ty::Option(Box::new(Ty::U32));
    let call = |op, arg, ret| Call {
        op,
        args: vec![arg],
        ret,
    };
    let wrap = call(Op::Wrap, Ty::U32, option.clone());
    let unwrap = call(Op::Unwrap, option.clone(), Ty::U32);
    let prev = [Step::Call(wrap.clone())];
    let mut changed = guard(false);
    changed.ops[1] = K(3);
    let mut effect = guard(false);
    effect.dynamic.push(0);
    let mut forwarded = guard(false);
    forwarded.ops = vec![G(0)];
    for adapter in [changed, effect, forwarded, guard(true), guard(false)] {
        let same = kind(&adapter) == Some(Sentinel::Void);
        let mut layout = Layout::default();
        layout.intern(Helper::Typed(wrap.clone()));
        layout.intern(Helper::Typed(unwrap.clone()));
        layout.intern(Helper::ArrayInput);
        layout.rechecks.insert((1, wrap.clone()), 1);
        layout.sentinels(&[adapter, guard(false), Adapter::default()]);
        assert_eq!(layout.uses, [1, usize::from(!same), 1]);
        assert_eq!(layout.repeated(&prev, 1).is_some(), same);
        assert!(layout.repeated(&prev, 0).is_none());
        assert!(layout.repeated(&prev, 2).is_none());
        assert!(layout.repeated(&[Step::Get(0)], 1).is_none());
    }
}

#[test]
fn rewrapping_a_checked_payload_does_not_remove_its_only_trap() {
    let mut p=crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn round(x:Option<u32>)->Option<u32> {Some(x.unwrap())}"
    ).unwrap();
    let before = p.methods[0].code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    assert_eq!(
        layout.sites[0]
            .iter()
            .filter(|s| matches!(s.action, Action::Recheck(_)))
            .count(),
        1
    );
    decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, before);
}
