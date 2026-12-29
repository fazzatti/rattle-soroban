//! Independent fixed-base logarithm oracle. Compare the entire input to
//! exact powers without using leading-zero counts or estimating digits.
use super::*;
use wasmi::{Caller, Engine, Linker, Store};
use wasmparser::{Operator as Op, Parser, Payload};
use z3::ast::Ast;

fn exact(value: &BV, signed: bool, base: u128, checked: bool) -> Outcome {
    let width = value.get_size();
    let zero = BV::from_u64(0, width);
    let invalid = if signed {
        value.bvsle(&zero)
    } else {
        value.eq(&zero)
    };
    let mut answer = word(4); // 1 <= x < base yields Some(0).
    let max = u128::MAX >> (128 - width);
    let mut power = base;
    let mut n = 1u64;
    while power <= max {
        let bound = word((power >> 64) as u64)
            .concat(word(power as u64))
            .extract(width - 1, 0);
        answer = value.bvuge(bound).ite(&word((n << 32) | 4), &answer);
        let Some(next) = power.checked_mul(base) else {
            break;
        };
        power = next;
        n += 1;
    }
    Outcome {
        word: invalid.ite(&word(2), &answer),
        trap: if checked {
            Bool::from_bool(false)
        } else {
            invalid
        },
    }
}

fn output(checked: bool) -> &'static str {
    if checked {
        "Option<u32>"
    } else {
        "u32"
    }
}

fn expression(base: u128, checked: bool) -> String {
    let prefix = if checked { "checked_" } else { "" };
    format!("{prefix}ilog{base}()")
}

#[test]
fn narrow_signed_inputs_and_wire_words_match_the_power_intervals() {
    let x = BV::new_const("narrow", 64);
    for width in [8, 16, 32] {
        for signed in [false, true] {
            let tag = if signed { 5 } else { 4 };
            let ty = if signed { "i" } else { "u" };
            let value = x.extract(31 + width, 32);
            for base in [2, 10] {
                for checked in [false, true] {
                    let body = format!("(x as {ty}{width}).{}", expression(base, checked));
                    let bytes = compile(&format!("x:{ty}32"), output(checked), &body);
                    let mut want = exact(&value, signed, base, checked);
                    want.trap = Bool::or(&[want.trap, x.extract(31, 0).ne(u32v(tag))]);
                    bitvector_unsat(
                        &body,
                        inequivalence(
                            Module::parse(&bytes).run("run", std::slice::from_ref(&x)),
                            want,
                        ),
                    );
                }
            }
        }
    }
}

fn kernel(f: Format, base: u128, checked: bool) -> Vec<u8> {
    compile(
        &format!("x:{}", f.ty),
        output(checked),
        &format!("x.{}", expression(base, checked)),
    )
}

fn wrong(f: Format, bytes: &[u8], base: u128, checked: bool) -> Bool {
    let x = BV::new_const("x", 64);
    let mut t = Trace {
        trap: f.valid(&x).not(),
        events: vec![],
        replies: vec![],
    };
    let native = f.unpack(&x, &mut t);
    let want = exact(&native, f.signed, base, checked);
    t.trap = Bool::or(&[t.trap, want.trap]);
    let m = Module::with_imports(bytes, &f.imports[..(f.width / 64) as usize]);
    let (observed, events) = m.scripted("run", &[x], &t.replies);
    t.counterexample(observed, &events, want.word)
}

// Zero plus every possible position of the highest one, leaving every
// bit below it symbolic. This makes the wide multipliers constant before
// bit blasting. The split applies to the input, never an intermediate.
fn classes(width: u32) -> impl Iterator<Item = BV> {
    let tail = BV::new_const(format!("lower_{width}"), width);
    (0..=width).map(move |len| match len {
        0 => BV::from_u64(0, width),
        1 => BV::from_u64(1, width),
        _ => BV::from_u64(1, width + 1 - len).concat(tail.extract(len - 2, 0)),
    })
}

fn split(f: Format, mismatch: &Bool) -> Bool {
    let x = BV::new_const("x", 64);
    // Keep malformed argument words, including invalid object metadata.
    let mut cases = vec![Bool::and(&[f.valid(&x).not(), mismatch.clone()])];
    for bits in classes(56) {
        let immediate = bits.concat(BV::from_u64(f.small, 8));
        cases.push(mismatch.substitute(&[(&x, &immediate)]).simplify());
    }
    let object = BV::new_const("handle", 32).concat(u32v(f.object));
    let lo = BV::new_const("reply0", 64);
    let hi = BV::new_const("reply1", 64);
    for bits in classes(f.width) {
        let full = bits.zero_ext(128 - f.width);
        cases.push(
            mismatch
                .substitute(&[
                    (&x, &object),
                    (&lo, &full.extract(63, 0)),
                    (&hi, &full.extract(127, 64)),
                ])
                .simplify(),
        );
    }
    Bool::or(&cases)
}

#[test]
fn fixed_bases_cover_all_words_and_each_failed_limb_access() {
    for f in FORMATS {
        for base in [2, 10] {
            for checked in [false, true] {
                let bytes = kernel(f, base, checked);
                let mut mismatch = wrong(f, &bytes, base, checked);
                if base == 10 {
                    mismatch = split(f, &mismatch);
                }
                let label = format!("{} {}", f.ty, expression(base, checked));
                bitvector_unsat(&label, mismatch);
            }
        }
    }
}

#[test]
fn decimal_power_can_share_the_upper_product_with_another_base() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub struct Kernel;
#[contractimpl]
impl Kernel {
    pub fn run(x:u128) -> u32 reads {} { x.ilog10() }
    pub fn ternary(x:u128) -> u32 reads {} { x.ilog(3) }
}"#,
    );
    let f = FORMATS[2];
    bitvector_unsat(
        "decimal comparison with a shared upper product",
        split(f, &wrong(f, &bytes, 10, false)),
    );
}

#[test]
fn literal_bases_specialize_but_a_block_must_run_even_for_zero() {
    let f = FORMATS[2];
    for (base, checked, method) in [(2, false, "x.ilog(2)"), (10, true, "x.checked_ilog(10)")] {
        let bytes = compile("x:u128", output(checked), method);
        bitvector_unsat(method, split(f, &wrong(f, &bytes, base, checked)));
    }
    let bytes = compile(
        "x:u32,allow:bool",
        "Option<u32>",
        "x.checked_ilog({ assert!(allow); 10u32 })",
    );
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, &bytes[..]).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, "run")
        .unwrap();
    let error = run.call(&mut store, (4, 0)).unwrap_err();
    assert_eq!(
        error.as_trap_code(),
        Some(wasmi::TrapCode::UnreachableCodeReached)
    );
    assert_eq!(run.call(&mut store, (4, 1)).unwrap(), 2);
    assert_eq!(
        run.call(&mut store, ((100 << 32) | 4, 1)).unwrap(),
        (2 << 32) | 4
    );
}

// Only the argument can be an object. The result must be a canonical
// U32Val, Void, or an explicit trap after a failed unwrap.
fn replay(f: Format, bytes: &[u8]) -> impl FnMut(u128) -> Option<u64> {
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::new(&engine);
    for (part, &(namespace, name, _)) in f.imports[..(f.width / 64) as usize].iter().enumerate() {
        linker
            .func_wrap(namespace, name, move |c: Caller<'_, u128>, raw: i64| {
                assert_eq!(raw, i64::from(f.object));
                (*c.data() >> (part * 64)) as i64
            })
            .unwrap();
    }
    let mut store = Store::new(&engine, 0u128);
    let module = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = module.get_typed_func::<i64, i64>(&store, "run").unwrap();
    move |n| {
        *store.data_mut() = n;
        let small = ((n as i64) << 8) | f.small as i64;
        let fits = if f.signed {
            (small >> 8) as u128 == n
        } else {
            n < 1 << 56
        };
        let arg = if fits { small } else { i64::from(f.object) };
        match run.call(&mut store, arg) {
            Ok(raw) => Some(raw as u64),
            Err(e) => {
                assert_eq!(
                    e.as_trap_code(),
                    Some(wasmi::TrapCode::UnreachableCodeReached)
                );
                None
            }
        }
    }
}

#[test]
fn rust_powers_and_neighbours_cross_every_limb_and_sign_boundary() {
    let mut cases = vec![0, 1, u128::MAX, u128::from(u64::MAX)];
    for base in [2u128, 10] {
        let mut n = base;
        loop {
            cases.extend([n - 1, n, n + 1]);
            let Some(next) = n.checked_mul(base) else {
                break;
            };
            n = next;
        }
    }
    for f in FORMATS {
        for base in [2, 10] {
            for checked in [false, true] {
                let bytes = kernel(f, base, checked);
                let mut run = replay(f, &bytes);
                for &n in &cases {
                    if f.width == 64 && n > u128::from(u64::MAX) {
                        continue;
                    }
                    let x = if f.width == 64 && f.signed {
                        n as i64 as u128
                    } else {
                        n
                    };
                    let log = if f.signed {
                        (x as i128).checked_ilog(base as i128)
                    } else {
                        x.checked_ilog(base)
                    };
                    let expected = match log {
                        Some(k) => Some((u64::from(k) << 32) | 4),
                        None if checked => Some(2),
                        None => None,
                    };
                    assert_eq!(
                        run(x),
                        expected,
                        "{} x={n} base={base} checked={checked}",
                        f.ty
                    );
                }
            }
        }
    }
}

#[test]
fn a_changed_low_word_equality_loses_the_last_decimal_power() {
    let f = FORMATS[2];
    let mut bytes = kernel(f, 10, false);
    let n = 10u128.pow(38);
    assert_eq!(replay(f, &bytes)(n), Some((38 << 32) | 4));
    let mut site = None;
    for item in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = item.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for window in ops.windows(3) {
            if let [(Op::I64Mul, _), (Op::I64LtU, at), (Op::I32And, _)] = window {
                assert!(site.replace(*at).is_none());
            }
        }
    }
    let at = site.unwrap();
    assert_eq!(bytes[at], 0x54);
    bytes[at] = 0x58; // i64.lt_u -> i64.le_u
    let witness = Bool::and(&[
        BV::new_const("x", 64).eq(word(u64::from(f.object))),
        BV::new_const("reply0", 64).eq(word(n as u64)),
        BV::new_const("reply1", 64).eq(word((n >> 64) as u64)),
        Bool::new_const("failed0").not(),
        Bool::new_const("failed1").not(),
        wrong(f, &bytes, 10, false),
    ]);
    assert_eq!(solver_for(witness).check(), SatResult::Sat);
    assert_eq!(replay(f, &bytes)(n), Some((37 << 32) | 4));
}
