use super::*;
use wasm_encoder::Encode;

fn program(extra: &str) -> Program {
    crate::soroban::build(&format!(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn view(a:u32,b:u32,c:u32)->u32 {{c.wrapping_sub(a).wrapping_add(b)}}\n{extra}"
    )).unwrap()
}

fn groups(layout: &Layout) -> Vec<Group> {
    layout
        .sites
        .iter()
        .flatten()
        .filter_map(|s| match s.action {
            Action::Group(g) => Some(g),
            _ => None,
        })
        .collect()
}

#[test]
fn the_last_word_can_be_used_first_and_the_previous_checks_stay_in_place() {
    let mut p=program("#[contract] pub fn pick(ok:bool,a:u32,b:u32,c:u32)->u32 {if ok {a} else {b.wrapping_add(c)}}");
    let before = p.methods.clone();
    let (bytes, layout) = encode(&p).unwrap();
    let fused = groups(&layout);
    assert_eq!(fused.len(), 2);
    let mut positions = fused.iter().map(|g| g.bounds()).collect::<Vec<_>>();
    positions.sort_by_key(|r| r.start);
    assert_eq!(positions, [0..9, 3..12]);
    for g in fused {
        assert_eq!(layout.bindings[g.helper], Binding::Identity);
        assert_eq!(layout.uses[g.helper], 6);
    }
    decode(&mut p, &bytes).unwrap();
    for (old, new) in before.iter().zip(&p.methods) {
        assert_eq!(old.code, new.code);
    }
}

#[test]
fn grouping_the_suffix_never_skips_a_malformed_prefix() {
    let mut p = program(
        "#[contract] pub fn pick(ok:bool,a:u32,b:u32,c:u32)->u32 {if ok {a} else {b.wrapping_add(c)}}",
    );
    let m = p.methods.iter_mut().find(|m| m.name == "pick").unwrap();
    assert_eq!(m.code[0], Step::Get(0));
    m.code[0] = Step::Result;
    assert!(emit(&p)
        .unwrap_err()
        .contains("cannot execute a specification"));
}

#[test]
fn another_user_or_an_expensive_module_keeps_the_validator() {
    for source in [
        "#[contract] pub fn single(a:u32)->u32 {a}",
        "#[contract] pub fn more(a:u32,b:u32,c:u32)->u32 {a}\n#[contract] pub fn third(a:u32,b:u32,c:u32)->u32 {b}",
        "#[contract] pub fn short(a:i32,b:u32,c:u32)->u32 {c}",
    ]{
        let mut p=program(source);
        let (bytes,layout)=encode(&p).unwrap();
        assert!(groups(&layout).is_empty());
        decode(&mut p,&bytes).unwrap();
    }
}

fn unary() -> Adapter {
    Adapter {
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
    }
}

#[test]
fn a_physical_alias_a_changed_validator_or_a_reordered_suffix_vetoes_the_rewrite() {
    let mut p = program("");
    let method = &mut p.methods[0];
    let Step::Call(check) = method.code[1].clone() else {
        panic!()
    };
    let mut layout = Layout {
        helpers: vec![Helper::Typed(check)],
        uses: vec![3],
        ..Layout::default()
    };
    let mut changed = unary();
    changed.ops[2] = I::I32Const(5);
    assert!(Group::candidate(&layout, &[changed], method, 3).is_none());
    method.code.swap(3, 6);
    assert!(Group::candidate(&layout, &[unary()], method, 3).is_none());
    method.code.swap(3, 6);
    method.code.swap(7, 8);
    assert!(Group::candidate(&layout, &[unary()], method, 3).is_none());
    method.code.swap(7, 8);
    assert!(Group::plan(&p, &mut layout, &[unary(), unary()])[0].is_none());
    assert!(layout.accepted.is_empty());
}

#[test]
fn every_operand_and_the_final_trap_are_bound_to_exact_replay() {
    let p = program("");
    let (_, mut layout) = encode(&p).unwrap();
    let g = groups(&layout)[0];
    let mut original = Vec::new();
    for i in 0..3 {
        for op in [I::LocalGet(i), I::I64Const(4), I::I64Xor] {
            op.encode(&mut original)
        }
        if i != 0 {
            I::I64Or.encode(&mut original)
        }
    }
    let failure = original.len();
    for op in [I::I32WrapI64, I::If(Block::Empty), I::Unreachable, I::End] {
        op.encode(&mut original)
    }
    let restore = |bytes: &[u8], layout: &Layout| -> Res<Code> {
        let mut reader = OperatorsReader::new(wasmparser::BinaryReader::new(bytes, 0));
        let mut code = vec![];
        g.lift(&mut reader, layout, &mut code)?;
        Ok(code)
    };
    assert_eq!(restore(&original, &layout).unwrap(), p.methods[0].code[..9]);
    for i in 0..original.len() {
        // Change an opcode, local, tag or block type, one byte at a time.
        let mut wrong = original.clone();
        wrong[i] ^= 1;
        let expected = if i < failure { "operand" } else { "trap" };
        assert!(
            restore(&wrong, &layout).unwrap_err().contains(expected),
            "{i}"
        );
    }
    layout.helpers[g.helper] = Helper::MulHigh;
    assert!(restore(&original, &layout)
        .unwrap_err()
        .contains("word check"));
}
