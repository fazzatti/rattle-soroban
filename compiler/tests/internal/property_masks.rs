//! Constant masks are a property of every use in the module, including
//! nested method bodies. Raw and indirect reads keep all bits observable.
use super::*;
use wasmi::{Engine, Linker, Module, Store};

fn query() -> Step {
    Step::Call(Call {
        op: Op::Unicode(Unicode::Properties),
        args: vec![Ty::U32],
        ret: Ty::U32,
    })
}

fn consumer(mask: u32, op: &str) -> Code {
    let mut steps = Expr::literal(Ty::U32, mask).code;
    steps.push(Step::Call(Call {
        op: Op::Arithmetic(op.into()),
        args: vec![Ty::U32; 2],
        ret: Ty::U32,
    }));
    steps
}

#[test]
fn the_property_union_includes_nested_access_and_every_method() {
    for (source, expected) in [
        (include_str!("../parity/inscriptions/contract.rt"), 0xc0),
        (include_str!("../parity/alphabet/contract.rt"), 0x6f),
        (include_str!("../unicode/context.rt"), 0xc0),
        (
            r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub fn count(x:u32)->bool {char::from_u32(x).unwrap_or('?').is_numeric()}"#,
            2,
        ),
    ] {
        let mut p = crate::soroban::build(source).unwrap();
        crate::soroban::frontend::constants::simplify(&mut p);
        let (bytes, layout) = encode(&p).unwrap();
        assert_eq!(layout.property_mask, Some(expected));
        let before = p.methods.clone();
        decode(&mut p, &bytes).unwrap();
        for (old, lifted) in before.iter().zip(&p.methods) {
            assert_eq!(old.code, lifted.code);
        }
    }
}

#[test]
fn an_unknown_use_overrides_projectable_consumers_even_across_methods() {
    let mut masked = vec![query()];
    masked.extend(consumer(1, "&"));
    let mut wrong_type = consumer(2, "&");
    let Step::Call(n) = &mut wrong_type[0] else {
        unreachable!()
    };
    n.ret = Ty::I32;
    for rest in [
        vec![],
        vec![Step::Set(0), Step::Get(0)],
        consumer(3, "|"),
        consumer(256, "&"),
        wrong_type,
    ] {
        let mut other = vec![query()];
        other.extend(rest);
        let mut layout = Layout::default();
        let space = linear::Space::default();
        layout.collect(&masked, &space);
        assert_eq!(layout.property_mask, Some(1));
        layout.collect(&other, &space);
        layout.collect(&masked, &space);
        assert_eq!(layout.property_mask, Some(u8::MAX));
    }
}

#[test]
fn emitted_projection_preserves_ascii_page_boundaries_tail_and_the_entry_guard() {
    let engine = Engine::default();
    let mut sizes = vec![];
    for mask in [None, Some(2), Some(0xc0), Some(0)] {
        // Synthetic direct reads exercise the general fallback alongside
        // the source-level method and context kernels above.
        let mut p = crate::soroban::build(
            "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn flags(x:u32)->u32 {x}",
        )
        .unwrap();
        let code = &mut p.methods[0].code;
        code.push(query());
        if let Some(bits) = mask {
            code.extend(consumer(bits, "&"));
        }
        let (bytes, layout) = encode(&p).unwrap();
        let mask = mask.unwrap_or(255);
        assert_eq!(layout.property_mask, Some(mask as u8));
        sizes.push(bytes.len());
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let mut store = Store::new(&engine, ());
        let instance = Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let run = instance
            .get_typed_func::<i64, i64>(&store, "flags")
            .unwrap();
        assert!(run.call(&mut store, 0).is_err());
        let tagged = |x: u32| (i64::from(x) << 32) | 4;
        for point in [
            0,
            9,
            48,
            65,
            127,
            128,
            0x301,
            1023,
            1024,
            0x2080,
            0x4e00,
            0x1f601,
            917999,
            918000,
            0x10ffff,
            u32::MAX,
        ] {
            let expected = Unicode::Properties.lookup(point, 0) & mask;
            assert_eq!(
                run.call(&mut store, tagged(point)).unwrap(),
                tagged(expected)
            );
        }
    }
    assert!(sizes[3] < sizes[1] && sizes[1] < sizes[2] && sizes[2] < sizes[0]);
}
