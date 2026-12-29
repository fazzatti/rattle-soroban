//! Compare the emitted Wasm with one exact (w+1)-bit sum or difference.
//! This oracle does not compare limbs or reconstruct the optimizer's
//! endpoint test. Keep all argument words and all host failures symbolic.
use super::*;
use wasmparser::{Operator as Op, Parser, Payload};

fn method(subtract: bool) -> &'static str {
    if subtract {
        "borrowing_sub"
    } else {
        "carrying_add"
    }
}

fn result(a: BV, b: BV, c: &BV, subtract: bool) -> [BV; 2] {
    let width = a.get_size();
    let a = a.zero_ext(1);
    let b = b.zero_ext(1).bvadd(c.extract(0, 0).zero_ext(width));
    let exact = if subtract { a.bvsub(b) } else { a.bvadd(b) };
    // A negative difference always has bit w set, even for -2^w.
    [
        exact.extract(width - 1, 0),
        exact.extract(width, width).zero_ext(63),
    ]
}

fn trace(x: Bool, y: Bool, c: &BV) -> Trace {
    Trace {
        trap: Bool::or(&[x.not(), y.not(), c.bvugt(word(1))]),
        events: vec![],
        replies: vec![],
    }
}

#[test]
fn narrow_arithmetic_reduces_at_the_receiver_width_and_returns_a_canonical_flag() {
    for (ty, width) in [("u8", 8), ("u16", 16), ("usize", 32), ("u32", 32)] {
        for subtract in [false, true] {
            let method = method(subtract);
            let body = if ty == "u32" {
                format!("a.{method}(b,c)")
            } else {
                format!("let (lo,flag)=(a as {ty}).{method}(b as {ty},c);(lo as u32,flag)")
            };
            let bytes = compile("a:u32,b:u32,c:bool", "(u32,bool)", &body);
            let args = inputs(false);
            let valid = |v: &BV| v.extract(31, 0).eq(u32v(4));
            let trace = trace(valid(&args[0]), valid(&args[1]), &args[2]);
            let cast = |v: &BV| v.extract(31 + width, 32);
            let [lo, bit] = result(cast(&args[0]), cast(&args[1]), &args[2], subtract);
            let packed = lo.zero_ext(32 - width).concat(u32v(4));
            unsat(
                &format!("{ty} {method} on arbitrary u32 and bool words"),
                compare(&bytes, vec![], &args, trace, [packed, bit]),
            );
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    Pair,
    Split,
    Field(bool),
    Discard(bool),
    Neither,
}

fn guest(f: Format, subtract: bool, shape: Shape) -> Vec<u8> {
    let ty = f.ty;
    let call = format!("a.{}(b,c)", method(subtract));
    let pair = format!("({ty},bool)");
    let (output, body) = match shape {
        Shape::Pair => (pair.as_str(), call),
        Shape::Split => (pair.as_str(), format!("let (lo,flag)={call};(lo,flag)")),
        Shape::Field(true) => ("bool", format!("{call}.1")),
        Shape::Field(false) => (ty, format!("{call}.0")),
        Shape::Discard(true) => ("bool", format!("let (_,flag)={call};flag")),
        Shape::Discard(false) => (ty, format!("let (lo,_)={call};lo")),
        Shape::Neither => ("bool", format!("let (_,_)={call};c")),
    };
    compile(&format!("a:{ty},b:{ty},c:bool"), output, &body)
}

fn wrong(bytes: &[u8], f: Format, subtract: bool, shape: Shape, args: &[BV]) -> Bool {
    let mut trace = trace(f.valid(&args[0]), f.valid(&args[1]), &args[2]);
    let operation = |trace: &mut Trace| {
        let a = f.unpack(&args[0], trace);
        let b = f.unpack(&args[1], trace);
        result(a, b, &args[2], subtract)
    };
    let [lo, mut bit] = operation(&mut trace);
    match shape {
        Shape::Pair | Shape::Split => {
            let low = f.pack(&lo, &Bool::from_bool(false), &mut trace);
            if matches!(shape, Shape::Split) {
                // Field computations reload the *saved* words. Script
                // even the second immutable read's possible host failure.
                bit = operation(&mut trace)[1].clone();
            }
            compare(bytes, f.imports.to_vec(), args, trace, [low, bit])
        }
        Shape::Field(high) | Shape::Discard(high) => {
            let (imports, expected) = if high {
                (&f.imports[..f.imports.len() - 1], bit)
            } else {
                (f.imports, f.pack(&lo, &Bool::from_bool(false), &mut trace))
            };
            let module = Module::with_imports(bytes, imports);
            let (actual, events) = module.scripted("run", args, &trace.replies);
            trace.counterexample(actual, &events, expected)
        }
        Shape::Neither => {
            // A discarded pair still decodes both operands. The retained
            // low computation can fail on either accessor or object creation,
            // but a successful call returns only the original Boolean.
            let _ = f.pack(&lo, &Bool::from_bool(false), &mut trace);
            let module = Module::with_imports(bytes, f.imports);
            let (actual, events) = module.scripted("run", args, &trace.replies);
            trace.counterexample(actual, &events, args[2].clone())
        }
    }
}

#[test]
fn wide_operands_keep_their_accessor_order_pack_at_most_once_and_trap_on_bad_words() {
    for f in [FORMATS[0], FORMATS[2]] {
        for subtract in [false, true] {
            for shape in [
                Shape::Pair,
                Shape::Split,
                Shape::Field(false),
                Shape::Field(true),
                Shape::Discard(false),
                Shape::Discard(true),
                Shape::Neither,
            ] {
                let bytes = guest(f, subtract, shape);
                unsat(
                    &format!("{} {} {shape:?}", f.ty, method(subtract)),
                    wrong(&bytes, f, subtract, shape, &inputs(false)),
                );
            }
        }
    }
}

#[test]
fn discarded_operands_in_wasmi_follow_rust_evaluation_and_division_failure() {
    use wasmi::{Engine, Linker, Store};

    // Record argument order without exposing the discarded pair. Rust's
    // checked division names the exact inputs on which the guest must trap.
    fn reference(a: u32, b: u32, c: bool, d: u32, subtract: bool) -> Option<u32> {
        let mut order = 0u32;
        let mut note = |digit: u32| order = 10 * order + digit;
        let x = {
            note(1);
            a
        };
        let y = {
            note(2);
            b.checked_div(d)?
        };
        let bit = {
            note(3);
            c
        };
        // Both result words are discarded. Only operand evaluation and
        // division failure are observable, including on the Rust 1.88 host.
        let _ = if subtract {
            x.wrapping_sub(y).wrapping_sub(u32::from(bit))
        } else {
            x.wrapping_add(y).wrapping_add(u32::from(bit))
        };
        Some(order)
    }

    let engine = Engine::default();
    for subtract in [false, true] {
        let body = format!(
            "let mut order=0u32;
             let (_,_) = ({{order=order*10+1;a}}).{}(
                 {{order=order*10+2;b/d}}, {{order=order*10+3;c}});
             order",
            method(subtract)
        );
        let bytes = compile("a:u32,b:u32,c:bool,d:u32", "u32", &body);
        let module = wasmi::Module::new(&engine, &bytes[..]).unwrap();
        let mut store = Store::new(&engine, ());
        let run = Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap()
            .get_typed_func::<(i64, i64, i64, i64), i64>(&store, "run")
            .unwrap();
        let tagged = |x: u32| (i64::from(x) << 32) | 4;
        for (a, b) in [(0, u32::MAX), (u32::MAX, u32::MAX), (7, 6)] {
            for c in [true, false] {
                for d in [0, 1, 2, u32::MAX] {
                    let actual =
                        run.call(&mut store, (tagged(a), tagged(b), i64::from(c), tagged(d)));
                    match reference(a, b, c, d, subtract) {
                        Some(value) => assert_eq!(actual.unwrap(), tagged(value)),
                        None => assert!(actual.is_err()),
                    }
                }
            }
        }
    }
}

#[test]
fn losing_equality_at_either_limb_is_detected_for_max_plus_one() {
    for f in [FORMATS[0], FORMATS[2]] {
        for subtract in [false, true] {
            let bytes = guest(f, subtract, Shape::Pair);
            let mut sites = vec![];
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
                for group in ops.windows(5) {
                    if let [(Op::I64Eq, at), (Op::LocalGet { .. }, _), (Op::I32WrapI64, _), (Op::I32And, _), (Op::I32Or, _)] =
                        group
                    {
                        sites.push(*at);
                    }
                }
            }
            let limbs = (f.width / 64) as usize;
            assert_eq!(sites.len(), limbs);
            // x = 2^56, y = MAX, bit = 1. A correct guest returns (x,true)
            // in both directions. Even a lost carry from the lower limb
            // leaves x's lowest word object-sized, so both traces allocate
            // the same two fresh handles. Fix every reply and exclude traps.
            let handle = |i: u64, tag: u32| word((i << 33) | u64::from(tag));
            let args = [handle(0, f.object), handle(1, f.object), word(1)];
            for at in sites {
                let mut changed = bytes.clone();
                assert_eq!(changed[at], 0x51);
                changed[at] = 0x52; // i64.eq -> i64.ne
                let solver = solver_for(wrong(&changed, f, subtract, Shape::Pair, &args));
                let reply = |i| BV::new_const(format!("reply{i}"), 64);
                for i in 0..limbs {
                    solver.assert(reply(i).eq(word(if i == 0 { 1 << 56 } else { 0 })));
                    solver.assert(reply(i + limbs).eq(word(u64::MAX)));
                }
                for i in 0..2 * limbs + 2 {
                    solver.assert(Bool::new_const(format!("failed{i}")).not());
                }
                solver.assert(reply(2 * limbs).eq(handle(2, f.object)));
                solver.assert(reply(2 * limbs + 1).eq(handle(3, 75)));
                assert_eq!(solver.check(), SatResult::Sat);
            }
        }
    }
}
