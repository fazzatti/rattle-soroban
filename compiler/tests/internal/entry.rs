//! Tag pairs are chosen after public aliases and local slots are final.
use super::*;
use std::fmt::Write;

fn program(distinct: usize, aliases: usize) -> Program {
    let mut s = String::from("#![dialect(Rust)]\n#![soroban]\n");
    for i in 0..distinct + aliases {
        let n = i % distinct + 1;
        writeln!(
            s,
            "#[contract] pub fn item{i}(x:u32,y:u32)->u32 {{
            x.wrapping_sub(y).wrapping_add({n}u32)
        }}"
        )
        .unwrap();
    }
    // Ensure enough unrelated physical bodies to run the planner,
    // even in the case just under the threshold.
    s.push_str(
        r#"#[contract] pub fn extra(x:u32)->u32 {x}
        #[contract] pub fn optional(ok:bool,x:u32)->u32 {if ok {x} else {0}}"#,
    );
    crate::soroban::build(&s).unwrap()
}

#[test]
fn shared_bodies_are_charged_once_and_each_logical_entry_round_trips() {
    for n in [MIN - 1, MIN] {
        let mut p = program(n, 5);
        let (bytes, layout) = encode(&p).unwrap();
        let before = p.methods.clone();
        let mut count = 0;
        for (method, sites) in p.methods.iter().zip(&layout.sites) {
            if let Some(Action::Entry(entry)) = sites.first().map(|s| s.action) {
                assert!(method.name.starts_with("item"));
                assert!(entry.forward_first);
                count += 1;
            }
        }
        assert_eq!(count, if n == MIN { n + 5 } else { 0 });
        assert_eq!(layout.body_for_method.iter().max().unwrap() + 1, n + 2);
        decode(&mut p, &bytes).unwrap();
        for (old, new) in before.iter().zip(&p.methods) {
            assert_eq!(old.code, new.code);
        }
        let mut bad = bytes.clone();
        let last = bad.last_mut().unwrap();
        *last ^= 1;
        assert!(decode(&mut p, &bad)
            .unwrap_err()
            .contains("canonical module"));
    }
}

fn check() -> Call {
    Call {
        op: Op::Check,
        args: vec![Ty::U32],
        ret: Ty::U32,
    }
}

// One-byte calls to the original validator and a two-byte target for
// the new trailing function. Include a local and a later erased site.
fn candidate() -> (Layout, Vec<Adapter>, Vec<BodyBytes<'static>>, Vec<usize>) {
    let adapter = Adapter {
        ops: vec![
            I::LocalGet(0),
            I::I32WrapI64,
            I::I32Const(4),
            I::I32Ne,
            I::If(Block::Empty),
            I::Unreachable,
            I::End,
            I::LocalGet(0),
        ],
        ..Adapter::default()
    };
    let mut layout = Layout {
        imports: 126,
        helpers: vec![Helper::Typed(check())],
        bindings: vec![Binding::Call(126)],
        retained: vec![0],
        ..Layout::default()
    };
    let mut methods = Vec::new();
    for i in 0..=MIN {
        let mut f = w::Function::new([(1, I64)]);
        let mut sites = Vec::new();
        for slot in 0..2 {
            f.instruction(&I::LocalGet(slot));
            sites.push(Site {
                at: f.byte_len(),
                action: Action::Adapter {
                    helper: 0,
                    address: None,
                },
            });
            f.instruction(&I::Call(126));
            if slot == 0 {
                f.instruction(&I::LocalSet(0));
            } else {
                f.instruction(&I::LocalTee(1));
            }
        }
        sites.push(Site {
            at: f.byte_len(),
            action: Action::Fold(Fold::Pass(2)),
        });
        let physical = i % MIN;
        f.instruction(&I::I64Const(physical as i64))
            .instruction(&I::I64Add)
            .instruction(&I::End);
        layout.body_for_method.push(physical);
        layout.sites.push(sites);
        methods.push(BodyBytes {
            arity: 2,
            export: Some("item"),
            bytes: f.into_raw_body(),
        });
    }
    (layout, vec![adapter], methods, (0..MIN).collect())
}

#[test]
fn exact_sites_and_pure_retained_checkers_are_both_required() {
    let (mut layout, mut adapters, mut methods, _) = candidate();
    let b = &mut methods[0];
    let mut sites = layout.sites[0].clone();
    assert!(prefix(b, &sites, &layout, &adapters).is_some());
    assert!(prefix(b, &sites[..1], &layout, &adapters).is_none());
    sites[1].at += 1;
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
    sites[1].at -= 1;
    sites[2].at -= 1;
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
    sites[2].at += 1;
    for action in [
        Action::Fold(Fold::Pass(0)),
        Action::Adapter {
            helper: 0,
            address: Some(Address {
                packed: 8,
                counter: None,
            }),
        },
    ] {
        let mut altered = sites.clone();
        altered[0].action = action;
        assert!(prefix(b, &altered, &layout, &adapters).is_none());
    }
    let start = sites[0].at;
    for at in [
        start - 1,
        start + 1,
        start + 3,
        sites[1].at - 1,
        sites[1].at + 1,
        sites[2].at - 1,
    ] {
        b.bytes[at] ^= 1;
        assert!(prefix(b, &sites, &layout, &adapters).is_none());
        b.bytes[at] ^= 1;
    }
    b.export = None;
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
    b.export = Some("public");
    layout.bindings[0] = Binding::Identity;
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
    layout.bindings[0] = Binding::Call(125);
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
    layout.bindings[0] = Binding::Call(126);
    adapters[0].ops[2] = I::I32Const(5);
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
    adapters[0].ops[2] = I::I32Const(4);
    adapters[0].checks.push((0, 1));
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
    adapters[0].checks.clear();
    layout.helpers[0] = Helper::Buffer(check());
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
    layout.helpers[0] = Helper::Typed(Call {
        op: Op::Representation,
        ..check()
    });
    assert!(prefix(b, &sites, &layout, &adapters).is_none());
}

#[test]
fn an_alias_with_other_logical_checks_vetoes_physical_replacement() {
    let (mut layout, adapters, mut methods, order) = candidate();
    layout.helpers.push(Helper::Typed(Call {
        op: Op::Convert,
        ..check()
    }));
    layout.bindings.push(Binding::Call(126));
    layout.sites[MIN][0].action = Action::Adapter {
        helper: 1,
        address: None,
    };
    assert!(combine(&mut methods, &order, &mut layout, &adapters).is_empty());
    assert!(layout
        .sites
        .iter()
        .all(|v| matches!(v[0].action, Action::Adapter { .. })));
}

#[test]
fn two_byte_targets_preserve_the_tee_and_every_later_site() {
    let (mut layout, adapters, mut methods, order) = candidate();
    let old = layout.sites[0][2].at;
    assert_eq!(
        combine(&mut methods, &order, &mut layout, &adapters).len(),
        1
    );
    assert_eq!(layout.sites[0][1].at, old - 3);
    assert_eq!(layout.sites[MIN][1].at, old - 3);
    let Action::Entry(entry) = layout.sites[0][0].action else {
        panic!()
    };
    assert_eq!(entry.target, 139);
    let check_lift = |bytes: &[u8], layout: &Layout| -> Res<Code> {
        let f = FunctionBody::new(BinaryReader::new(bytes, 0));
        let mut ops = f.get_operators_reader().unwrap();
        let mut code = vec![];
        entry.lift(&mut ops, layout, &mut code)?;
        assert!(matches!(ops.read(), Ok(W::LocalTee { local_index: 1 })));
        assert_eq!(ops.original_position(), old - 3);
        Ok(code)
    };
    let bytes = &mut methods[0].bytes;
    assert_eq!(
        check_lift(bytes, &layout).unwrap(),
        [
            Step::Get(0),
            Step::Call(check()),
            Step::Set(0),
            Step::Get(1),
            Step::Call(check())
        ]
    );
    let begin = layout.sites[0][0].at;
    for at in [begin + 1, begin + 3, begin + 5, old - 4] {
        bytes[at] ^= 1;
        assert!(check_lift(bytes, &layout)
            .unwrap_err()
            .contains("paired entry"));
        bytes[at] ^= 1;
    }
    layout.helpers[0] = Helper::Typed(Call {
        op: Op::Convert,
        ..check()
    });
    assert!(check_lift(bytes, &layout)
        .unwrap_err()
        .contains("integer entry"));
}

// Turn the retained tee into a set followed by the first argument.
// The erased store/read after it must remain at the next instruction.
fn reading_first() -> (Layout, Vec<Adapter>, Vec<BodyBytes<'static>>, Vec<usize>) {
    let (mut layout, adapters, mut methods, order) = candidate();
    for (sites, body) in layout.sites.iter_mut().zip(&mut methods) {
        let end = sites[2].at;
        assert_eq!(&body.bytes[end - 2..end], &[0x22, 1]);
        body.bytes.splice(end - 2..end, [0x21, 1, 0x20, 0]);
        sites[2].at += 2;
    }
    (layout, adapters, methods, order)
}

#[test]
fn reversing_equal_checks_supplies_the_first_word_and_restores_both_logical_stores() {
    let (mut layout, adapters, mut methods, order) = reading_first();
    let old = layout.sites[0][2].at;
    assert_eq!(
        combine(&mut methods, &order, &mut layout, &adapters).len(),
        1
    );
    let Action::Entry(mut entry) = layout.sites[0][0].action else {
        panic!()
    };
    assert!(entry.forward_first);
    for sites in &layout.sites {
        assert_eq!(sites[1].at, old - 7);
        assert!(matches!(sites[1].action, Action::Fold(Fold::Pass(2))));
    }
    let bytes = &mut methods[0].bytes;
    let read = |entry: Entry, bytes: &[u8], layout: &Layout| -> Res<Code> {
        let f = FunctionBody::new(BinaryReader::new(bytes, 0));
        let mut ops = f.get_operators_reader().unwrap();
        let mut code = vec![];
        entry.lift(&mut ops, layout, &mut code)?;
        assert_eq!(ops.original_position(), old - 7);
        assert!(matches!(ops.read(), Ok(W::I64Const { value: 0 })));
        Ok(code)
    };
    assert_eq!(
        read(entry, bytes, &layout).unwrap(),
        [
            Step::Get(0),
            Step::Call(check()),
            Step::Set(0),
            Step::Get(1),
            Step::Call(check()),
            Step::Set(1),
            Step::Get(0),
        ]
    );
    let first = layout.sites[0][0].at;
    assert_eq!(&bytes[first..first + 4], &[0x20, 1, 0x20, 0]);
    bytes.swap(first + 1, first + 3);
    assert!(read(entry, bytes, &layout).is_err());
    bytes.swap(first + 1, first + 3);
    layout.helpers.push(Helper::Typed(Call {
        op: Op::Check,
        args: vec![Ty::I32],
        ret: Ty::I32,
    }));
    entry.helpers[1] = 1;
    assert!(read(entry, bytes, &layout)
        .unwrap_err()
        .contains("different entry checks"));
}

#[test]
fn a_logical_alias_on_the_get_keeps_the_regular_pair_for_every_shared_body() {
    let (mut layout, adapters, mut methods, order) = reading_first();
    let get = layout.sites[MIN][2].at - 2;
    // The same bytes serve the first and last methods. Only the last
    // names a copied local at the first read. Its zero-width transfer
    // and physical read have the same offset, after the second set.
    let sites = &mut layout.sites[MIN];
    sites.insert(
        2,
        Site {
            at: get,
            action: Action::Fold(Fold::Transfer {
                from: 0,
                helper: None,
                to: Some(2),
            }),
        },
    );
    sites.insert(
        3,
        Site {
            at: get,
            action: Action::Fold(Fold::Read { slot: 2, source: 0 }),
        },
    );
    sites[2].at -= 2;
    assert!(prefix(&methods[MIN], &layout.sites[MIN], &layout, &adapters).is_none());
    layout.sites[MIN][2].at += 2;
    assert_eq!(
        combine(&mut methods, &order, &mut layout, &adapters).len(),
        1
    );
    for i in [0, MIN] {
        let Action::Entry(entry) = layout.sites[i][0].action else {
            panic!()
        };
        assert!(!entry.forward_first);
        let f = FunctionBody::new(BinaryReader::new(&methods[0].bytes, 0));
        let mut ops = f.get_operators_reader().unwrap();
        entry.lift(&mut ops, &layout, &mut vec![]).unwrap();
        assert!(matches!(ops.read(), Ok(W::LocalSet { local_index: 1 })));
        assert_eq!(ops.original_position(), get - 3);
        assert!(matches!(ops.read(), Ok(W::LocalGet { local_index: 0 })));
    }
    assert_eq!(layout.sites[MIN][1].at, get - 3);
    assert_eq!(layout.sites[MIN][2].at, get - 3);
    assert_eq!(layout.sites[MIN][3].at, get - 1);
    assert!(matches!(
        layout.sites[1][0].action,
        Action::Entry(Entry {
            forward_first: true,
            ..
        })
    ));
}

#[test]
fn neither_a_tee_nor_a_different_read_can_be_consumed_as_get_zero() {
    let (layout, adapters, mut methods, _) = reading_first();
    let sites = &layout.sites[0];
    let b = &mut methods[0];
    let end = sites[2].at;
    for (offset, value) in [(4, 0x22), (1, 1)] {
        let original = std::mem::replace(&mut b.bytes[end - offset], value);
        assert!(prefix(b, sites, &layout, &adapters).unwrap().1.is_none());
        b.bytes[end - offset] = original;
    }
}
