//! Selection works on already coalesced, physical bodies.
use super::*;
use wasmparser::{Operator, Parser, Payload};

fn immediate(value: i64) -> Adapter {
    Adapter {
        ops: vec![I::I64Const(value)],
        ..Adapter::default()
    }
}

#[test]
fn a_movable_word_has_no_arguments_scratch_or_relocations() {
    let value = (65537i64 << 32) | 4;
    let mut plain = immediate(value);
    assert_eq!(candidate(&plain, 0, 4), Some((15, value)));
    assert_eq!(candidate(&plain, 0, 5), Some((22, value)));
    assert!(candidate(&plain, 0, usize::MAX).unwrap().0 > MAX_EXTRA);
    assert_eq!(candidate(&plain, 1, 4), None);
    plain.locals = 1;
    assert_eq!(candidate(&plain, 0, 4), None);
    plain.locals = 0;
    plain.dynamic.push(0);
    assert_eq!(candidate(&plain, 0, 4), None);
    plain.dynamic.clear();
    plain.checks.push((0, 1));
    assert_eq!(candidate(&plain, 0, 4), None);
    plain.ops.push(I::Drop);
    assert_eq!(candidate(&plain, 0, 4), None);
}

fn place(uses: &[usize]) -> Layout {
    let mut layout = Layout {
        imports: 2,
        ..Layout::default()
    };
    let mut bodies = vec![];
    for (i, &count) in uses.iter().enumerate() {
        let value = 65537 + i as i64;
        layout.intern(Helper::Typed(Call {
            op: Op::Literal(value.to_string()),
            args: vec![],
            ret: Ty::U32,
        }));
        layout.uses[i] = count;
        layout.retained.push(i);
        layout.bindings.push(Binding::Call(2 + i as u32));
        bodies.push(immediate((value << 32) | 4));
    }
    layout.place_literals(&bodies);
    layout
}

#[test]
fn cold_budget_limits_globals_and_the_largest_repeated_words_get_first_choice() {
    let cold = place(&[6, 6, 6]);
    assert!(cold.globals.is_empty());
    assert_eq!(cold.retained, [0, 1, 2]);
    let selected = place(&[9, 4, 10, 8, 6]);
    assert_eq!(selected.retained, [3, 4]);
    assert_eq!(selected.bindings[3], Binding::Call(2));
    assert_eq!(selected.bindings[4], Binding::Call(3));
    assert_eq!(
        selected.bindings[1],
        Binding::Constant((65538i64 << 32) | 4)
    );
    for i in [0, 2] {
        let ops = selected.expand(selected.bindings[i]).collect::<Vec<_>>();
        let [I::GlobalGet(index)] = ops.as_slice() else {
            panic!("expected a single global.get")
        };
        assert_eq!(
            selected.globals[*index as usize],
            ((65537 + i as i64) << 32) | 4
        );
    }
    let many = place(&[4; 390]);
    assert_eq!(many.globals.len(), 128);
    assert_eq!(many.retained.len(), 390 - 130 - 128);
    for layout in [cold, selected, many] {
        let removed = layout.bindings.len() - layout.retained.len();
        assert!(layout.globals.len() * 10711 <= removed * 7556);
    }
}

#[test]
fn the_canonical_module_binds_static_values_before_replay() {
    let mut source = String::from(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub struct C;\n#[contractimpl] impl C {\n",
    );
    for n in 0..4 {
        source.push_str(&format!("pub fn f{n}(x:u32)->u32 reads {{}} {{ (x.wrapping_add(65537) ^ 123456789).wrapping_sub(2147483649) ^ {n} }}\n"));
    }
    source.push('}');
    let mut program = crate::soroban::build(&source).unwrap();
    let bytes = emit(&program).unwrap();
    let mut positions = vec![];
    for item in Parser::new(0).parse_all(&bytes) {
        if let Payload::GlobalSection(section) = item.unwrap() {
            for g in section {
                let g = g.unwrap();
                assert!(!g.ty.mutable && !g.ty.shared);
                let mut ops = g.init_expr.get_operators_reader();
                positions.push(ops.original_position() + 1);
                assert!(matches!(ops.read().unwrap(), Operator::I64Const { .. }));
            }
        }
    }
    assert_eq!(positions.len(), 2);
    for pos in positions {
        let mut candidate = bytes.clone();
        candidate[pos] ^= 1;
        wasmparser::Validator::new()
            .validate_all(&candidate)
            .unwrap();
        assert!(decode(&mut program, &candidate)
            .unwrap_err()
            .contains("canonical module"));
    }
    decode(&mut program, &bytes).unwrap();
}
