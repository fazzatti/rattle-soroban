use super::*;
use crate::soroban::{backend, host};
use wasmi::{Engine, Linker, Module, Store};

fn source(text: &str) -> String {
    format!(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl}};
        #[contract] pub struct Text;
        #[contractimpl] impl Text {{
            pub fn check(n:u32) -> bool {{
                let s = {text:?};
                s.is_char_boundary(n as usize)
            }}
        }}"#
    )
}

fn compile(src: &str, mode: crate::OptimizationGoal) -> Vec<u8> {
    let mut p = crate::soroban::build(src).unwrap();
    p.defs.optimization = mode;
    super::super::simplify(&mut p);
    backend::forward_rows(&mut p);
    let methods = p.methods.clone();
    let wasm = backend::emit(&p).unwrap();
    backend::decode(&mut p, &wasm).unwrap();
    for (m, original) in p.methods.iter().zip(methods) {
        assert_eq!(m.code, original.code);
    }
    wasm
}

fn needs_byte(m: &Module) -> bool {
    let (_, module, name, ..) = *host::get("bytes_get").unwrap();
    m.imports()
        .any(|i| i.module() == module && i.name() == name)
}

#[test]
fn constant_ascii_prefixes_retain_the_slice_and_drop_the_probe() {
    for src in [
        include_str!("../parity/compat/contract.rt"),
        include_str!("../parity/extensions/contract.rt"),
    ] {
        for mode in [
            crate::OptimizationGoal::Cpu,
            crate::OptimizationGoal::Memory,
        ] {
            let exe = compile(src, mode);
            let module = Module::new(&Engine::default(), &exe[..]).unwrap();
            assert!(!needs_byte(&module));
            let (_, prefix, slice, ..) = *host::get("bytes_slice").unwrap();
            assert!(module
                .imports()
                .any(|i| i.module() == prefix && i.name() == slice));
        }
    }
}

#[test]
fn all_ascii_and_utf8_positions_match_rust_including_past_end() {
    for text in ["A_09z", "", "èß🌊", "A\0z"] {
        let exe = compile(&source(text), crate::OptimizationGoal::Memory);
        let engine = Engine::default();
        let module = Module::new(&engine, &exe[..]).unwrap();
        // The local-only version does not import a host accessor even for
        // non-ASCII text. Exercise every result, including interior bytes.
        let linker = Linker::new(&engine);
        let word = |n: u32| (i64::from(n) << 32) | 4;
        let mut store = Store::new(&engine, ());
        let vm = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = vm.get_typed_func::<i64, i64>(&store, "check").unwrap();
        for n in (0..=text.len() as u32 + 1).chain([u32::MAX]) {
            assert_eq!(
                run.call(&mut store, word(n)).unwrap(),
                i64::from(text.is_char_boundary(n as usize))
            );
        }
        assert!(run.call(&mut store, word(0) | 0x100).is_err());
    }
}

#[test]
fn exclude_unknown_lengths_aliases_and_custom_probe_bodies() {
    let ty = Ty::Slice(Box::new(Ty::U8), 4);
    let data = Expr::one(ty.clone(), Step::Get(0));
    let pos = Expr::one(Ty::U32, Step::Get(1));
    let n = Expr::one(Ty::U32, Step::Get(2));
    let types = [ty.clone(), Ty::U32, Ty::U32, ty.clone()];
    let boundary = text::boundary(&data, &pos, &n).code;
    let mut facts = Ascii::default();
    facts.bind(&[], &types, 0);
    facts.bind(&[Step::Get(3)], &types, 0);
    facts.bind(&arrays::len(&data).code, &types, 2);
    assert!(facts.checked(&boundary, &types).is_none());
    facts.literals.insert(0);
    facts.bind(&arrays::len(&data).code, &types, 2);
    assert!(facts.checked(&boundary, &types).is_some());
    let mut changed = boundary;
    if let Some(Step::If(a, _)) = changed.last_mut() {
        a.push(Step::Drop);
    }
    assert!(facts.checked(&changed, &types).is_none());
    let other = Expr::one(ty, Step::Get(3));
    let wrong = text::boundary(&other, &pos, &n).code;
    assert!(facts.checked(&wrong, &types).is_none());
    assert!(facts
        .checked(&wrong, &[Ty::Bytes, Ty::I32, Ty::U32, Ty::Bytes])
        .is_none());
}
