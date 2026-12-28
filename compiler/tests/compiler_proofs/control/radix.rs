//! Compare the emitted narrow parser with Rust's integer results. Each error
//! gets a distinct i32 outside the range of every successful narrow parse.
use super::*;
use std::num::IntErrorKind;
use wasm_encoder::{Encode, Instruction};
use wasmparser::{Operator, OperatorsReader, Parser, Payload};

#[test]
fn a_valid_digit_fits_the_accumulator_and_agrees_with_the_cutoff() {
    // Start with zero. Every continued iteration has accepted a magnitude
    // x <= limit. Write limit = q * base + r, covering both signed limits
    // and every other maximum through u16::MAX. Fixing the base keeps the
    // arithmetic linear, without assuming any particular input length.
    let [x, q, r, d] = ["prefix", "quotient", "remainder", "digit"].map(Int::new_const);
    for base in 2i64..=36 {
        let limit = &q * base + &r;
        let next = &x * base + &d;
        let cutoff = Bool::or(&[x.gt(&q), Bool::and(&[x.eq(&q), d.gt(&r)])]);
        unsat(
            &format!("narrow magnitude, base {base}"),
            Bool::and(&[
                q.ge(0),
                r.ge(0),
                r.lt(base),
                d.ge(0),
                d.lt(base),
                x.ge(0),
                x.le(&limit),
                limit.le(65535),
                Bool::or(&[next.ge(1i64 << 32), next.gt(&limit).xor(&cutoff)]),
            ]),
        );
    }
}

fn kernel(ty: &str, text: &str, runtime: bool) -> Vec<u8> {
    // Bind the text before parsing to exercise the loop even in decimal.
    let (args, parse) = if runtime {
        ("base:u32", format!("{ty}::from_str_radix(text,base)"))
    } else {
        ("", format!("text.parse::<{ty}>()"))
    };
    let value = if ty.starts_with("NonZero") {
        "v.get()"
    } else {
        "v"
    };
    artifact(&format!(
        r#"#![dialect(Rust)]
        #![soroban]
        use core::num::{{IntErrorKind,NonZeroI8,NonZeroU16}};
        #[contract]pub struct Parser;
        #[contractimpl]impl Parser {{
            pub fn run({args})->i32 reads {{}} {{
                let text={text:?};
                match {parse} {{
                    Ok(v)=>{value} as i32,
                    Err(e)=>match e.kind() {{
                        IntErrorKind::Empty=>65537,
                        IntErrorKind::InvalidDigit=>65538,
                        IntErrorKind::PosOverflow=>65539,
                        IntErrorKind::NegOverflow=>65540,
                        IntErrorKind::Zero=>65541,
                        _=>65542,
                    }}
                }}
            }}
        }}"#
    ))
}

fn reference(ty: &str, text: &str, base: u32) -> i32 {
    let parsed = match ty {
        "u8" => u8::from_str_radix(text, base).map(i32::from),
        "u16" => u16::from_str_radix(text, base).map(i32::from),
        "i8" => i8::from_str_radix(text, base).map(i32::from),
        "i16" => i16::from_str_radix(text, base).map(i32::from),
        "NonZeroI8" => text
            .parse::<std::num::NonZeroI8>()
            .map(|v| i32::from(v.get())),
        "NonZeroU16" => text
            .parse::<std::num::NonZeroU16>()
            .map(|v| i32::from(v.get())),
        _ => unreachable!(),
    };
    parsed.unwrap_or_else(|err| match err.kind() {
        IntErrorKind::Empty => 65537,
        IntErrorKind::InvalidDigit => 65538,
        IntErrorKind::PosOverflow => 65539,
        IntErrorKind::NegOverflow => 65540,
        IntErrorKind::Zero => 65541,
        _ => panic!("unexpected integer error {err}"),
    })
}

fn encoded(n: i32) -> u64 {
    (u64::from(n as u32) << 32) | 5
}

fn oracle(ty: &str, text: &str, raw: &BV) -> Outcome {
    let base = raw.extract(63, 32);
    let answer = (2..=36).fold(word(0), |rest, radix| {
        let output = word(encoded(reference(ty, text, radix)));
        base.eq(u32v(radix)).ite(&output, &rest)
    });
    Outcome {
        word: answer,
        trap: Bool::or(&[
            u32_tag(raw).not(),
            base.bvult(u32v(2)),
            base.bvugt(u32v(36)),
        ]),
    }
}

// An immutable global can hold the bound in place of a function constant.
// Reject a division or remainder anywhere in this closed parser kernel.
fn minimum_sites(bytes: &[u8]) -> Vec<usize> {
    let mut sites = vec![];
    let mut inspect = |ops: OperatorsReader<'_>| {
        for step in ops.into_iter_with_offsets() {
            let (op, at) = step.unwrap();
            match op {
                Operator::I64Const { value } if value == (128i64 << 32) | 4 => sites.push(at),
                Operator::I32DivU
                | Operator::I32DivS
                | Operator::I64DivU
                | Operator::I64DivS
                | Operator::I32RemU
                | Operator::I32RemS
                | Operator::I64RemU
                | Operator::I64RemS => panic!("unexpected division in narrow parser"),
                _ => {}
            }
        }
    };
    for item in Parser::new(0).parse_all(bytes) {
        match item.unwrap() {
            Payload::CodeSectionEntry(body) => inspect(body.get_operators_reader().unwrap()),
            Payload::GlobalSection(globals) => {
                for global in globals {
                    inspect(global.unwrap().init_expr.get_operators_reader());
                }
            }
            _ => {}
        }
    }
    sites
}

#[test]
fn every_radix_word_keeps_the_signed_limits_and_first_error() {
    let raw = BV::new_const("runtime_radix", 64);
    let args = std::slice::from_ref(&raw);
    for (ty, text) in [
        ("u8", "+fF"),
        ("i8", "-80"),
        ("u16", "FFFF"),
        ("i16", "-8000"),
        ("i8", "7f?"),
        ("i8", "80?"),
        ("u8", ""),
        ("i16", "-"),
    ] {
        let bytes = kernel(ty, text, true);
        let mismatch = |bytes: &[u8]| {
            inequivalence(
                Module::parse(bytes).run("run", args),
                oracle(ty, text, &raw),
            )
        };
        let sites = minimum_sites(&bytes);
        require_unsat(
            &format!("{ty} {text:?}, all radix words"),
            memory_solver_for(mismatch(&bytes)),
        );
        if text == "-80" {
            // Reject MIN as if the negative magnitude had the same
            // maximum as the positive one. Keep every other word intact.
            let [at] = sites.as_slice() else {
                panic!("expected one signed limit")
            };
            let mut replacement = vec![];
            Instruction::I64Const((127i64 << 32) | 4).encode(&mut replacement);
            let mut changed = bytes.clone();
            changed[*at..*at + replacement.len()].copy_from_slice(&replacement);
            let hex = (16u64 << 32) | 4;
            let wrong = Bool::and(&[raw.eq(word(hex)), mismatch(&changed)]);
            assert_eq!(memory_solver_for(wrong).check(), SatResult::Sat);
            let replay = |module: &[u8]| {
                let engine = wasmi::Engine::default();
                let module = wasmi::Module::new(&engine, module).unwrap();
                let mut store = wasmi::Store::new(&engine, ());
                let instance = wasmi::Linker::new(&engine)
                    .instantiate_and_start(&mut store, &module)
                    .unwrap();
                let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
                run.call(&mut store, hex as i64).unwrap() as u64
            };
            assert_eq!(replay(&bytes), encoded(-128));
            assert_eq!(replay(&changed), encoded(65540));
        }
    }
}

#[test]
fn decimal_invalid_bytes_do_not_trap_or_mask_an_earlier_overflow() {
    for (ty, text) in [
        ("u8", "255/"),
        ("u8", "256/"),
        ("i8", "-129"),
        ("i16", "-32768"),
        ("NonZeroI8", "-00"),
        ("NonZeroI8", "-128"),
        ("NonZeroU16", "65535"),
    ] {
        let expected = word(encoded(reference(ty, text, 10)));
        prove(
            &format!("{ty} {text:?}"),
            &kernel(ty, text, false),
            &[],
            total(expected),
        );
    }
}
