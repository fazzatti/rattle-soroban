use super::*;
use I::{I64Const as K, LocalGet as G, LocalSet as S, LocalTee as T};

fn frame(ops: &[I<'static>], args: usize, locals: u32) -> Option<Template> {
    Adapter {
        ops: ops.to_vec(),
        locals,
        ..Adapter::default()
    }
    .frame(args, 1)
}
#[test]
fn a_frame_requires_a_dominating_write_and_a_closed_return_path() {
    let branch = I::If(Block::Empty);
    for ops in [
        vec![G(1)],
        vec![
            G(0),
            I::I32WrapI64,
            branch.clone(),
            K(0),
            S(1),
            I::End,
            G(1),
        ],
        vec![G(0), I::Return],
        vec![G(0), I::Br(0)],
        vec![G(0), I::Call(1)],
        vec![I::Else],
        vec![I::End],
        vec![G(0), I::I32WrapI64, branch],
    ] {
        assert!(frame(&ops, 1, 1).is_none(), "{ops:?}");
    }
    assert!(frame(&[G(0), I::Call(0)], 1, 0).is_some());
    let good = frame(&[G(0), K(1), I::I64Add, T(1), G(1), I::I64Mul], 1, 1).unwrap();
    assert!(good.framed());
    assert!(matches!(
        good.ops.as_slice(),
        [K(1), I::I64Add, T(0), G(0), I::I64Mul]
    ));
    // Pop in the reverse of the source evaluation order.
    let sub = frame(
        &[G(0), K(32), I::I64ShrU, G(1), K(32), I::I64ShrU, I::I64Sub],
        2,
        0,
    )
    .unwrap();
    assert!(matches!(
        sub.ops.as_slice(),
        [S(0), K(32), I::I64ShrU, G(0), K(32), I::I64ShrU, I::I64Sub]
    ));
    let reuse = frame(&[G(0), G(0), I::I64Mul], 1, 0).unwrap();
    assert!(matches!(reuse.ops.as_slice(), [T(0), G(0), I::I64Mul]));
}

#[test]
fn relocation_targets_and_large_frames_remain_ordinary_calls() {
    assert!(frame(&[G(0)], 5, 0).is_none());
    assert!(frame(&[K(0)], 0, 9).is_none());
    assert!(frame(&vec![K(0); 97], 0, 0).is_none());
    let mut c = Adapter {
        ops: vec![K(0), I::Call(0)],
        ..Adapter::default()
    };
    c.checks.push((1, 0));
    assert!(c.frame(0, 1).is_none());
    c.checks.clear();
    c.dynamic.push(0);
    assert!(c.frame(0, 1).is_none());
}

#[test]
fn nested_direct_frames_relocate_both_shared_and_new_calls_across_128() {
    let mut layout = Layout {
        imports: 126,
        ..Layout::default()
    };
    for n in 0..3 {
        let id = layout.intern(Helper::Typed(Call {
            op: Op::Field(n.to_string()),
            args: vec![Ty::Val],
            ret: Ty::U64,
        }));
        layout.direct.insert(id as usize);
        layout.retained.push(id as usize);
        layout.bindings.push(Binding::Call(layout.imports + id));
    }
    let old = vec![I::Call(0), I::Call(128)];
    layout.templates.push(Template {
        bytes: host_checks::encoded(&old),
        ops: old,
    });
    let adapters = [
        Adapter {
            ops: vec![G(0), I::Call(2), K(7), I::I64Add],
            checks: vec![(1, 2)],
            ..Adapter::default()
        },
        Adapter {
            ops: vec![G(0), I::GlobalGet(0), I::I64Xor],
            ..Adapter::default()
        },
        Adapter {
            ops: vec![G(0), I::I64Eqz, I::I64ExtendI32U],
            ..Adapter::default()
        },
    ];
    assert!(layout.inline_frames(&adapters));
    assert_eq!(layout.retained, [2]);
    assert_eq!(
        layout.bindings,
        [Binding::Inline(1), Binding::Inline(2), Binding::Call(126)]
    );
    assert_eq!(layout.templates[0].bytes, [0x10, 0, 0x10, 126]);
    assert_eq!(layout.templates[1].bytes, [0x10, 126, 0x42, 7, 0x7c]);
    assert!(matches!(
        layout.templates[2].ops.as_slice(),
        [I::GlobalGet(0), I::I64Xor]
    ));
    assert!(!layout.inline_frames(&adapters));
}
