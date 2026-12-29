//! Test the allocation boundary independently of frontend name layout.
use super::*;
use Step::{Get, Set};
use I::{LocalGet as G, LocalSet as S, LocalTee as T};

#[test]
fn stack_values_can_outlive_a_slot_but_live_intervals_cannot_overlap() {
    let empty = Slots::plan(&[G(0), G(1)], 2, 171);
    assert_eq!(empty.locals, 0);
    assert_eq!((empty.physical(0), empty.physical(1)), (0, 1));

    // Read 155, then save the operand to a different logical slot.
    let chain = Slots::plan(&[S(155), G(155), T(2), G(2), S(3), G(3)], 2, 171);
    assert_eq!(chain.locals, 1);
    for id in [155, 2, 3] {
        assert_eq!(chain.physical(id), 2);
    }
    // A long-lived large index may be shifted down, never force a
    // frequent small index up across an unsigned LEB boundary.
    let joined = Slots::plan(&[S(130), S(1), G(1), G(130), S(2), G(2)], 1, 140);
    assert_eq!(joined.locals, 2);
    assert_eq!(joined.physical(130), 2);
    assert_eq!(joined.physical(1), 1);
    assert_eq!(joined.physical(2), 1);
}

#[test]
fn incoming_zeros_branches_loop_backedges_and_scratch_are_protected() {
    let plan = Slots::plan(
        &[
            S(3),
            G(3),
            I::Block(Block::Empty),
            I::If(Block::Empty),
            S(5),
            I::End,
            I::End,
            G(5),
            G(7),
            S(9),
            G(9),
            I::Loop(Block::Empty),
            I::If(Block::Empty),
            S(11),
            I::End,
            I::Loop(Block::Empty),
            G(16),
            I::End,
            G(15),
            I::End,
            G(11),
            S(13),
            G(13),
            I::End,
        ],
        2,
        15,
    );
    let physical = |slot| plan.physical(slot);
    assert_ne!(physical(3), physical(5));
    assert_ne!(physical(3), physical(7));
    assert_ne!(physical(5), physical(7));
    for i in [3, 5, 7, 9, 13] {
        assert_ne!(physical(11), physical(i));
        assert!(physical(i) < physical(15));
    }
    assert!(physical(11) < physical(15));
    assert_eq!(physical(16), physical(15) + 1);
    assert_eq!(physical(16) as usize + 1, 2 + plan.locals);
}

#[test]
fn aliases_and_erased_sites_retain_logical_slots_across_a_leb_boundary() {
    let mut program = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(flag:bool,a:u32,b:u32)->u32 {a}",
    )
    .unwrap();
    let method = &mut program.methods[0];
    method.locals.resize(170, Ty::U32);
    method.code.truncate(9); // keep all three incoming checks
    method.code.extend([
        Get(0),
        Step::If(vec![Get(1)], vec![Get(2)]),
        Set(154),
        Get(154),
        Get(154),
        Step::Call(Call {
            op: Op::Arithmetic("wrapping_add".into()),
            args: vec![Ty::U32, Ty::U32],
            ret: Ty::U32,
        }),
        Set(155),
        Get(155),
        Set(159),
        Get(0),
        Step::If(vec![Get(159)], vec![Get(155)]),
    ]);
    let expected = method.code.clone();
    let (bytes, layout) = encode(&program).unwrap();
    let sites = &layout.sites[0];
    assert!(sites.iter().any(|s| matches!(
        s.action,
        Action::Local(Rename {
            kind: Access::Tee,
            slot: 154,
            physical: 3
        })
    )));
    assert!(sites.iter().any(|s| matches!(
        s.action,
        Action::Local(Rename {
            kind: Access::Set,
            slot: 155,
            physical: 3
        })
    )));
    assert!(sites.iter().any(|s| matches!(
        s.action,
        Action::Fold(Fold::Read {
            slot: 159,
            source: 3
        })
    )));
    lift::decode(&mut program, &bytes).unwrap();
    assert_eq!(program.methods[0].code, expected);
}

#[test]
fn replay_checks_both_local_opcode_and_physical_operand() {
    let site = Rename {
        kind: Access::Get,
        slot: 154,
        physical: 3,
    };
    for bytes in [&[0x20, 4][..], &[0x21, 3], &[0x22, 3], &[0x20]] {
        let mut ops = wasmparser::OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
        let mut code = vec![];
        assert!(site
            .lift(&mut ops, &mut code)
            .unwrap_err()
            .contains("compacted local"));
        assert!(code.is_empty());
    }
}

#[test]
fn allocation_addresses_use_the_relocated_loop_counter() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract]pub fn run(n:u32)->u32{
            let mut total=0u32;
            #[bounded(20)] for i in 0..n {
                let row=[i,n];
                let view=&row[..];
                total=total.wrapping_add(view[0]);
            }
            total
        }"#,
    )
    .unwrap();
    // Force a gap before the physical counter regardless of source DCE.
    p.methods[0].locals.resize(170, Ty::U32);
    let before = p.methods[0].code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    assert!(layout.sites[0].iter().any(|s| matches!(s.action,
        Action::Adapter{address:Some(Address{counter:Some(slot),..}),..} if slot<128)));
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, before);
}

#[test]
#[cfg(feature = "compiler")]
fn terminal_vector_induction_still_uses_the_logical_index_and_bound() {
    let source = r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub fn visit(xs:Vec<u32>)
            reads {} reads { for i in 0..xs.len() {} }
        {
            let unused=7u32;
            for i in 0..xs.len() {}
        }"#;
    let p = crate::soroban::build(source).unwrap();
    let (_, layout) = encode(&p).unwrap();
    assert!(layout.sites[0]
        .iter()
        .any(|s| matches!(s.action, Action::Local(_))));
    let good = crate::compile(source, true).unwrap();
    good.checks
        .unwrap()
        .verify_wasm(&good.wasm, None, None)
        .unwrap();
}

#[test]
fn a_reused_slot_can_remove_a_copy_and_expose_a_tee() {
    let ops = [
        I::I64Const(9),
        S(3),
        I::I64Const(5),
        S(4),
        G(3),
        S(5),
        G(4),
        G(5),
        I::I64Add,
        I::End,
    ];
    let slots = Slots::plan(&ops, 1, 6);
    assert_eq!(slots.physical(3), slots.physical(5));
    assert_ne!(slots.physical(3), slots.physical(4));
    let expected = [
        CopyStep::Tee {
            slot: 4,
            physical: slots.physical(4),
        },
        CopyStep::Get(3),
        CopyStep::Set(5),
        CopyStep::Get(4),
    ];
    let copies = slots.copies(&ops, &[], 1, 6);
    assert_eq!(copies, BTreeMap::from_iter((3..=6).zip(expected)));
    let mut code = vec![];
    let bytes = [0x22, slots.physical(4) as u8];
    let mut input = wasmparser::OperatorsReader::new(wasmparser::BinaryReader::new(&bytes, 0));
    for step in expected {
        step.lift(&mut input, &mut code).unwrap();
    }
    assert!(input.eof());
    assert_eq!(code, [Set(4), Get(3), Set(5), Get(4)]);
    for bad in [
        &[0x22, slots.physical(3) as u8][..],
        &[0x21, slots.physical(4) as u8],
        &[],
    ] {
        let mut input = wasmparser::OperatorsReader::new(wasmparser::BinaryReader::new(bad, 0));
        assert!(expected[0].lift(&mut input, &mut vec![]).is_err());
    }
    let alias = |at| Site {
        at,
        action: Action::Fold(Fold::Read { slot: 2, source: 3 }),
    };
    assert!(slots.copies(&ops, &[alias(4)], 1, 6).is_empty());
    assert_eq!(slots.copies(&ops, &[alias(6)], 1, 6).len(), 2);
    for block in [
        vec![S(3), G(4)],
        vec![G(3), S(4)],
        vec![G(0), S(0)],
        vec![S(8), G(8)],
        vec![S(4), I::Drop, G(4)],
    ] {
        assert!(slots.copies(&block, &[], 1, 6).is_empty());
    }
}

#[test]
#[cfg(feature = "compiler")]
fn an_erased_conversion_stays_between_the_two_logical_slot_operations() {
    // Both encoders write a prefix and reuse the slot of its old view.
    let mut p = crate::soroban::build(include_str!("../parity/alphabet/contract.rt")).unwrap();
    crate::soroban::frontend::constants::simplify(&mut p);
    let index = p.methods.iter().position(|m| m.name == "units").unwrap();
    let before = p.methods[index].code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    let sites = &layout.sites[index];
    let mut copies = 0;
    for (end, site) in sites.iter().enumerate() {
        if !matches!(site.action, Action::Copy(CopyStep::Set(_))) {
            continue;
        }
        let start = sites[..end]
            .iter()
            .rposition(|s| matches!(s.action, Action::Copy(CopyStep::Get(_))))
            .unwrap();
        assert_eq!(sites[start].at, site.at);
        assert!(end > start + 1);
        for between in &sites[start + 1..end] {
            assert_eq!(between.at, site.at);
            assert!(
                matches!(between.action,Action::Adapter{helper,..} if layout.bindings[helper]==Binding::Identity)
            );
        }
        copies += 1;
    }
    assert_eq!(copies, 2);
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[index].code, before);
}
