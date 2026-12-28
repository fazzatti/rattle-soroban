//! Check the encoded words as declared by Wasm. Each of the three
//! literals has four uses and each exported body has a different sum.
use super::*;
use wasm_encoder as w;
use wasmparser::{Parser, Payload, Validator};

fn initializer(bytes: &[u8], index: usize) -> usize {
    let section = unique(
        Parser::new(0)
            .parse_all(bytes)
            .filter_map(|item| match item.unwrap() {
                Payload::GlobalSection(reader) => Some(reader),
                _ => None,
            }),
    );
    let global = section.into_iter().nth(index).unwrap().unwrap();
    global.init_expr.get_operators_reader().original_position()
}

#[test]
fn distinct_repeated_words_preserve_wrapping_sums_and_reject_malformed_inputs() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub struct Adjustments;
        #[contractimpl] impl Adjustments {
            pub fn total(x:u32)->u32 reads {} {
                x.wrapping_add(65537u32).wrapping_add(123456789u32).wrapping_add(2147483649u32)
            }
            pub fn credit(x:u32)->u32 reads {} {
                x.wrapping_add(65537u32).wrapping_add(123456789u32).wrapping_sub(2147483649u32)
            }
            pub fn offset(x:u32)->u32 reads {} {
                x.wrapping_add(65537u32).wrapping_sub(123456789u32).wrapping_add(2147483649u32)
            }
            pub fn debit(x:u32)->u32 reads {} {
                x.wrapping_sub(65537u32).wrapping_sub(123456789u32).wrapping_sub(2147483649u32)
            }
        }"#,
    );
    let module = Module::parse(&bytes);
    let [a, b, c] = [65_537_i64, 123_456_789, 2_147_483_649];
    let literals = [a, b, c].map(|n| (n << 32) | 4);
    let globals: Vec<_> = module
        .globals
        .iter()
        .enumerate()
        .filter_map(|(i, n)| literals.contains(n).then_some(i))
        .collect();
    assert!(globals.len() >= 2, "missing repeated constant globals");

    let args = [BV::new_const("input_word", 64)];
    let input = &args[0];
    let valid = input.extract(31, 0).eq(u32v(4));
    let wrong = |m: &Module<'_>, name: &str, delta: i64| {
        inequivalence(
            m.run(name, &args),
            Outcome {
                word: input
                    .extract(63, 32)
                    .bvadd(u32v(delta as u32))
                    .concat(u32v(4)),
                trap: valid.not(),
            },
        )
    };
    let total = a + b + c;
    for (name, delta) in [
        ("total", total),
        ("credit", a + b - c),
        ("offset", a - b + c),
        ("debit", -total),
    ] {
        unsat(name, wrong(&module, name, delta));
    }

    // Locate the first pooled word by the actual instruction in total.
    // Neither the original index nor the replacement depends on a
    // particular helper ordering or the choice of inline constant.
    let (from, site) = body(&module, module.exports["total"])
        .into_iter()
        .find_map(|(op, at)| match op {
            Op::GlobalGet { global_index } if globals.contains(&(global_index as usize)) => {
                Some((global_index as usize, at))
            }
            _ => None,
        })
        .unwrap();
    let to = globals
        .into_iter()
        .find(|&i| module.globals[i] != module.globals[from])
        .unwrap();
    let changed_index = retarget(&bytes, site, 0x23, from, to);

    // Independently flip payload bit 0 in the signed LEB initializer.
    // Bit 32 is in the fifth payload byte. Leave all continuation bits,
    // the sign and the low 32 bits (including the U32 tag) unchanged.
    let init = initializer(&bytes, from);
    assert_eq!(bytes[init], 0x42);
    assert!(bytes[init + 1..init + 5]
        .iter()
        .all(|byte| byte & 0x80 != 0));
    let mut changed_word = bytes.clone();
    changed_word[init + 5] ^= 0x10;
    assert_eq!(
        Module::parse(&changed_word).globals[from],
        module.globals[from] ^ (1_i64 << 32)
    );

    for mutant in [&changed_index, &changed_word] {
        let sample = witness(
            wrong(&Module::parse(mutant), "total", total),
            valid.clone(),
            &args,
        );
        let n = (sample[0] >> 32) as u32;
        let expected = (u64::from(n.wrapping_add(total as u32)) << 32) | 4;
        assert_eq!(replay(&bytes, "total", &sample), expected);
        assert_ne!(replay(mutant, "total", &sample), expected);
    }
}

const WORD: w::GlobalType = w::GlobalType {
    val_type: w::ValType::I64,
    mutable: false,
    shared: false,
};

#[test]
fn mutable_shared_nonword_and_computed_globals_are_outside_the_model() {
    for (ty, init) in [
        (
            w::GlobalType {
                mutable: true,
                ..WORD
            },
            w::ConstExpr::i64_const(0),
        ),
        (
            w::GlobalType {
                shared: true,
                ..WORD
            },
            w::ConstExpr::i64_const(0),
        ),
        (
            w::GlobalType {
                val_type: w::ValType::I32,
                ..WORD
            },
            w::ConstExpr::i32_const(0),
        ),
        (
            WORD,
            w::ConstExpr::i64_const(1).with_i64_const(2).with_i64_add(),
        ),
    ] {
        let mut globals = w::GlobalSection::new();
        globals.global(ty, &init);
        let mut module = w::Module::new();
        module.section(&globals);
        let bytes = module.finish();
        if !ty.shared {
            // Validation alone permits these. The evaluator must still
            // reject any declaration outside the modeled subset.
            Validator::new().validate_all(&bytes).unwrap();
        }
        assert!(std::panic::catch_unwind(|| Module::parse(&bytes)).is_err());
    }
}

#[test]
fn a_global_read_after_an_early_return_cannot_replace_the_live_word() {
    let mut types = w::TypeSection::new();
    types.ty().function([], [w::ValType::I64]);
    let mut functions = w::FunctionSection::new();
    functions.function(0);
    let mut globals = w::GlobalSection::new();
    globals.global(WORD, &w::ConstExpr::i64_const(-7));
    globals.global(WORD, &w::ConstExpr::i64_const(42));
    let mut exports = w::ExportSection::new();
    exports.export("take", w::ExportKind::Func, 0);
    let mut code = w::CodeSection::new();
    let mut f = w::Function::new([]);
    f.instruction(&w::Instruction::GlobalGet(0))
        .instruction(&w::Instruction::Return)
        .instruction(&w::Instruction::GlobalGet(1))
        .instruction(&w::Instruction::End);
    code.function(&f);
    let mut module = w::Module::new();
    module
        .section(&types)
        .section(&functions)
        .section(&globals)
        .section(&exports)
        .section(&code);
    let bytes = module.finish();
    let expected = replay(&bytes, "take", &[]);
    assert_eq!(expected, (-7_i64) as u64);
    unsat(
        "global after return",
        inequivalence(
            Module::parse(&bytes).run("take", &[]),
            Outcome {
                word: word(expected),
                trap: Bool::from_bool(false),
            },
        ),
    );
}
