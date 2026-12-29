//! Check every shift distance including zero, both sides of the
//! 64-bit boundary and full-width multiples. An object contributes one
//! unconstrained limb per accessor and each host operation can fail.
use super::*;
use wasmparser::{Operator as Op, Parser, Payload};

fn wrong(f: Format, bytes: &[u8], left: bool) -> Bool {
    let args = ["x", "n"].map(|s| BV::new_const(s, 64));
    let mut trace = Trace {
        trap: Bool::and(&[f.valid(&args[0]), args[1].extract(31, 0).eq(u32v(4))]).not(),
        events: vec![],
        replies: vec![],
    };
    let value = f.unpack(&args[0], &mut trace);
    let amount = args[1].extract(63, 32).zero_ext(f.width - 32);
    let rotated = if left {
        value.bvrotl(&amount)
    } else {
        value.bvrotr(&amount)
    };
    let expected = f.pack(&rotated, &Bool::from_bool(false), &mut trace);
    let module = Module::with_imports(bytes, f.imports);
    let (actual, events) = module.scripted("run", &args, &trace.replies);
    trace.counterexample(actual, &events, expected)
}

#[test]
fn signed_and_unsigned_rotations_keep_the_full_bit_pattern() {
    for f in FORMATS {
        let ty = f.ty;
        for (method, left) in [("rotate_left", true), ("rotate_right", false)] {
            let bytes = compile(&format!("x:{ty},n:u32"), ty, &format!("x.{method}(n)"));
            unsat(&format!("{ty} {method}"), wrong(f, &bytes, left));
            if ty != "u128" || !left {
                continue;
            }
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
                for pair in ops.windows(3) {
                    if let [(Op::I64Const { value: 64 }, _), (Op::I64And, at), (Op::I32WrapI64, _)] =
                        pair
                    {
                        sites.push(*at);
                    }
                }
            }
            let [at] = sites.as_slice() else {
                panic!("missing or ambiguous half exchange")
            };
            let mut changed = bytes.clone();
            assert_eq!(changed[*at], 0x83);
            changed[*at] = 0x84; // i64.or would always exchange the two limbs
            assert_eq!(solver_for(wrong(f, &changed, left)).check(), SatResult::Sat);
        }
    }
}
