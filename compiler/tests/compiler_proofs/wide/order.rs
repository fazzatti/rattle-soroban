//! Compare the compiled method with one signed or unsigned integer per
//! input, including failure of each individual host accessor. The second
//! export supplies a real arithmetic use of every required accessor.
use super::*;

fn kernel(f: Format, op: &str) -> Vec<u8> {
    let t = f.ty;
    let (result, body) = match op {
        "min" | "max" => (t, format!("x.{op}(y)")),
        _ => ("bool", format!("x {op} y")),
    };
    artifact(&format!(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub struct Order;
#[contractimpl]
impl Order {{
    pub fn run(x:{t},y:{t})->{result} reads {{}} {{ {body} }}
    pub fn bits(x:{t},y:{t})->{t} reads {{}} {{ x & y }}
}}"#
    ))
}

fn obligation(f: Format, op: &str, bytes: &[u8]) -> Bool {
    let x = BV::new_const("left", 64);
    let y = BV::new_const("right", 64);
    let mut trace = Trace {
        trap: Bool::and(&[f.valid(&x), f.valid(&y)]).not(),
        events: vec![],
        replies: vec![],
    };
    let mut read = |arg: &BV, part: usize, enabled: Bool| {
        let small = f.immediate(arg);
        let piece = trace.call(
            part,
            Bool::and(&[enabled, small.not()]),
            std::slice::from_ref(arg),
        );
        let start = part as u32 * 64;
        small.ite(
            &f.extend(&arg.extract(63, 8), f.width - 56)
                .extract(start + 63, start),
            &piece,
        )
    };
    let (a, b) = if f.width == 128 {
        let hi_x = read(&x, 1, Bool::from_bool(true));
        let hi_y = read(&y, 1, Bool::from_bool(true));
        let equal = hi_x.eq(&hi_y);
        let lo_x = read(&x, 0, equal.clone());
        let lo_y = read(&y, 0, equal);
        (hi_x.concat(lo_x), hi_y.concat(lo_y))
    } else {
        (
            read(&x, 0, Bool::from_bool(true)),
            read(&y, 0, Bool::from_bool(true)),
        )
    };
    // A disabled low half is arbitrary. It cannot affect the full-width
    // ordering of unequal high halves.
    let lt = if f.signed { a.bvslt(&b) } else { a.bvult(&b) };
    let gt = if f.signed { a.bvsgt(&b) } else { a.bvugt(&b) };
    let expected = match op {
        "min" => gt.ite(&y, &x),
        "max" => gt.ite(&x, &y),
        "==" => flag(a.eq(&b), 64),
        "!=" => flag(a.ne(&b), 64),
        "<" => flag(lt, 64),
        "<=" => flag(gt.not(), 64),
        ">" => flag(gt, 64),
        ">=" => flag(lt.not(), 64),
        _ => unreachable!(),
    };
    let m = Module::with_imports(bytes, f.imports);
    let (actual, events) = m.scripted("run", &[x, y], &trace.replies);
    trace.counterexample(actual, &events, expected)
}

#[test]
fn existing_word_accessors_cover_all_comparisons_and_keep_equal_handles() {
    for f in FORMATS {
        for op in ["<", "<=", ">", ">=", "==", "!=", "min", "max"] {
            let bytes = kernel(f, op);
            unsat(&format!("{} {op}", f.ty), obligation(f, op, &bytes));
        }
    }
}

#[test]
fn the_low_half_of_a_negative_i128_is_still_unsigned() {
    use wasmparser::{Operator, Parser, Payload};
    let f = FORMATS[3];
    let mut bytes = kernel(f, "<");
    let mut offsets = vec![];
    for payload in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            // The signed packer also compares two unsigned numbers.
            // Select the low-limb branch after the two accessor calls.
            for window in ops.windows(5) {
                if let [(Operator::LocalGet { local_index: x }, _), (Operator::Call { function_index: a }, _), (Operator::LocalGet { local_index: y }, _), (Operator::Call { function_index: b }, _), (Operator::I64LtU, offset)] =
                    window
                {
                    assert_eq!(a, b);
                    assert_ne!(x, y);
                    offsets.push(*offset);
                }
            }
        }
    }
    assert_eq!(offsets.len(), 1);
    let p = offsets[0];
    assert_eq!(bytes[p], 0x54);
    bytes[p] = 0x53; // i64.lt_s
    let solver = solver_for(obligation(f, "<", &bytes));
    assert_eq!(solver.check(), SatResult::Sat);
}

// The unary sign tests can use a sole accessor, a shared arithmetic
// decoder or an existing object comparator. Freeze the host request as
// well as the returned bit, including the failure prefix in each case.
#[test]
fn signed_zero_comparisons_observe_only_the_sign_of_the_highest_word() {
    for f in [FORMATS[1], FORMATS[3]] {
        let name = f.ty;
        let high = usize::from(f.width == 128);
        for op in ["<", ">="] {
            for mode in ["single", "shared", "object"] {
                let extra = match mode {
                    "object" => "pub fn same(a:Bytes,b:Bytes)->bool reads {} {a==b}".to_string(),
                    "shared" => {
                        format!("pub fn bits(a:{name},b:{name})->{name} reads {{}} {{a & b}}")
                    }
                    _ => String::new(),
                };
                let bytes = artifact(&format!(
                    r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub struct Sign;
#[contractimpl]
impl Sign {{
   pub fn run(x:{name})->bool reads {{}} {{x {op} 0}}
   {extra}
}}"#
                ));
                let x = BV::new_const("amount", 64);
                let small = f.immediate(&x);
                let mut trace = Trace {
                    trap: f.valid(&x).not(),
                    events: vec![],
                    replies: vec![],
                };
                let mut args = vec![x.clone()];
                let names = match mode {
                    "object" => {
                        args.push(word(f.small));
                        vec![("x", "0", 2)]
                    }
                    "shared" => f.imports.to_vec(),
                    _ => vec![f.imports[high]],
                };
                let reply = trace.call(if mode == "shared" { high } else { 0 }, small.not(), &args);
                let negative = small.ite(
                    &x.extract(63, 8).bvslt(BV::from_u64(0, 56)),
                    &reply.bvslt(word(0)),
                );
                let expected = flag(if op == "<" { negative } else { negative.not() }, 64);
                let m = Module::with_imports(&bytes, &names);
                let (out, events) = m.scripted("run", &[x], &trace.replies);
                unsat(
                    &format!("{name} {op} zero, {mode}"),
                    trace.counterexample(out, &events, expected),
                );
            }
        }
    }
}
