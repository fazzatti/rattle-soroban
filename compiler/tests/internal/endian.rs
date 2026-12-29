use super::*;

fn program(methods: &str) -> Program {
    crate::soroban::build(&format!("#![dialect(Rust)]\n#![soroban]\n{methods}")).unwrap()
}

fn round_trip(methods: &str) -> Layout {
    let mut p = program(methods);
    let original: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    let (wasm, layout) = encode(&p).unwrap();
    lift::decode(&mut p, &wasm).unwrap();
    for (m, code) in p.methods.iter().zip(original) {
        assert_eq!(m.code, code, "{}", m.name);
    }
    layout
}

fn pairs(layout: &Layout) -> impl Iterator<Item = &Pair> {
    layout.helpers.iter().filter_map(|h| match h {
        Helper::Endian(pair) => Some(pair.as_ref()),
        _ => None,
    })
}

#[test]
fn encode_has_a_fresh_slot_and_the_single_reader_can_use_a_frame() {
    let layout = round_trip(
        r#"#[contract]pub fn pick(n:u32)->u32 {
            let a=n.to_be_bytes();
            let b=if n==0 {1u32} else {n^42};
            let c=b.to_be_bytes();
            u32::from_be_bytes(a) ^ c[1] as u32
        }"#,
    );
    assert_eq!(layout.imports, 0);
    assert_eq!(pairs(&layout).count(), 2);
    let mut starts = vec![];
    let mut framed = false;
    for site in &layout.sites[0] {
        match site.action {
            Action::Adapter {
                helper,
                address: Some(a),
            } if matches!(layout.helpers[helper], Helper::Endian(_)) => {
                assert!(matches!(layout.bindings[helper], Binding::Call(_)));
                assert_eq!(a.packed >> 32, 4);
                assert!(a.counter.is_none());
                starts.push(a.packed as u32);
            }
            Action::Frame { helper, .. } if matches!(layout.helpers[helper], Helper::Endian(_)) => {
                framed = true;
            }
            _ => {}
        }
    }
    assert!(framed);
    assert_eq!(starts.len(), 2);
    assert!(starts[1] >= starts[0] + 32);
    for pair in pairs(&layout) {
        let mut code = vec![];
        assert!(pair.restore(&mut code, !pair.writes(), false).is_err());
        assert!(pair.restore(&mut code, pair.writes(), true).is_err());
        assert!(code.is_empty());
    }
}

#[test]
fn a_repeated_write_keeps_the_planned_loop_displacement() {
    let layout = round_trip(
        r#"#[contract]pub fn stamp(n:u32)->u32 {
            let row=[n,42u32,3u32];
            let mut checksum=0u32;
            row.chunks(1).for_each(|part|{
                let packet=part[0].to_be_bytes();
                checksum^=packet[1] as u32;
            });
            checksum
        }"#,
    );
    assert!(layout.sites[0].iter().any(|s| matches!(
        s.action,
        Action::Adapter { helper, address: Some(Address { counter: Some(_), .. }) }
            if matches!(&layout.helpers[helper],Helper::Endian(p) if p.writes())
    )));
}

#[test]
fn mixed_orders_across_exports_only_replace_an_otherwise_unused_swap() {
    let reads = r#"
        #[contract]pub fn both(n:u32)->u32 {
            let row=[n as u8,2u8,3u8,4u8];
            u32::from_be_bytes(row)^u32::from_le_bytes(row)
        }"#;
    let layout = round_trip(reads);
    assert_eq!(pairs(&layout).count(), 1);
    assert!(!pairs(&layout).next().unwrap().writes());
    let standalone = round_trip(&format!(
        "{reads}
        #[contract]pub fn other(n:u32)->u32 {{n.swap_bytes()}}"
    ));
    assert_eq!(pairs(&standalone).count(), 0);

    // Signed and unsigned words share a physical store, across methods.
    // The existing swap is still needed for the big-endian writer.
    let mixed = round_trip(&format!(
        "{reads}
        #[contract]pub fn writer(n:u32)->u32 {{let b=n.to_be_bytes(); b[1] as u32}}
        #[contract]pub fn native(n:u32)->u32 {{let b=(n as i32).to_le_bytes(); b[0] as u32}}"
    ));
    assert_eq!(pairs(&mixed).count(), 0);
    let host = round_trip(
        r#"#[contract]pub fn external(n:u32)->u32 {
        let b=n.to_be_bytes();
        u32::from_be_bytes(b)^env::get_ledger_sequence()
    }"#,
    );
    assert!(host.imports > 0);
    assert_eq!(pairs(&host).count(), 0);
}

#[test]
fn exact_width_and_adjacency_are_required_even_when_a_word_looks_private() {
    let p = program("#[contract]pub fn run(n:u32)->u32{let b=n.to_be_bytes(); b[0] as u32}");
    let spaces = linear::Space::plans(&p);
    let private = &spaces[0];
    let op = |op, from, ret| {
        Step::Call(Call {
            op: Op::Bits(op),
            args: vec![from],
            ret,
        })
    };
    let swap = op(BitOp::SwapBytes, Ty::U32, Ty::U32);
    let store = op(BitOp::EncodeLe, Ty::U32, Ty::BytesN(4));
    let read = op(BitOp::DecodeLe, Ty::BytesN(4), Ty::U32);
    let steps = [read, swap.clone(), store.clone()];
    let mut plan = Plan::default();
    plan.scan(
        &[Step::Block(steps.to_vec())],
        private,
        &mut BTreeSet::new(),
    );
    assert!(plan.pair(&steps, private).is_some());
    assert!(plan.pair(&steps[1..], private).is_none());
    assert!(adjacent(&steps, &linear::Space::default()).is_none());
    for bad in [
        vec![swap.clone(), Step::Drop, store.clone()],
        vec![swap.clone(), op(BitOp::EncodeLe, Ty::U32, Ty::BytesN(2))],
        vec![swap.clone(), op(BitOp::EncodeLe, Ty::I32, Ty::BytesN(4))],
        vec![op(BitOp::SwapBytes, Ty::I32, Ty::U32), store],
        vec![op(BitOp::DecodeLe, Ty::BytesN(2), Ty::U32), swap],
        vec![
            op(BitOp::DecodeLe, Ty::BytesN(1), Ty::U8),
            op(BitOp::SwapBytes, Ty::U8, Ty::U8),
        ],
    ] {
        assert!(adjacent(&bad, private).is_none());
    }
}
