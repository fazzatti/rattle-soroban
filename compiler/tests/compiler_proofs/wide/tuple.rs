//! Decode a tuple of independent result blocks. Observe every read,
//! object construction, possible trap and both actual vector words.
use super::*;
use z3::ast::Ast;

fn difference(f: Format, bytes: &[u8]) -> Bool {
    let args = ["x", "y"].map(|s| BV::new_const(s, 64));
    let mut trace = Trace {
        trap: Bool::and(&args.each_ref().map(|x| f.valid(x))).not(),
        events: vec![],
        replies: vec![],
    };
    // Immutable operands must be read exactly once, whether they are
    // small values or host objects. Keep caller failures independent.
    let [a, b] = args
        .each_ref()
        .map(|x| f.extend(&f.unpack(x, &mut trace), 1));
    let expected = [a.bvadd(&b), a.bvsub(&b)].map(|exact| {
        let reduced = exact.extract(f.width - 1, 0);
        let failed = f.extend(&reduced, 1).ne(&exact);
        f.pack(&reduced, &failed, &mut trace)
    });
    carry::compare(bytes, f.imports.to_vec(), &args, trace, expected)
}

#[test]
fn checked_member_failure_never_exits_the_enclosing_tuple() {
    for f in FORMATS {
        let ty = f.ty;
        let bytes = compile(
            &format!("x:{ty},y:{ty}"),
            &format!("(Option<{ty}>,Option<{ty}>)"),
            "(x.checked_add(y),x.checked_sub(y))",
        );
        unsat(
            &format!("{ty} checked sum and difference"),
            difference(f, &bytes),
        );
        // Change the None word immediately before a member exit.
        let mut damaged = bytes.clone();
        let mut position = None;
        for item in wasmparser::Parser::new(0).parse_all(&bytes) {
            let wasmparser::Payload::CodeSectionEntry(body) = item.unwrap() else {
                continue;
            };
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            if let Some(at) = ops.windows(2).find_map(|pair| match pair {
                [(wasmparser::Operator::I64Const {value:2}, at),(wasmparser::Operator::Br {..},_)] => Some(*at),
                _ => None,
            }) {
                position = Some(at);
                break;
            }
        }
        let at = position.unwrap();
        assert_eq!(&damaged[at..at + 2], &[0x42, 2]);
        damaged[at + 1] = 0;
        assert_eq!(solver_for(difference(f, &damaged)).check(), SatResult::Sat);
    }
}

fn mask_diff(f: Format, wasm: &[u8], args: &[BV; 3]) -> Bool {
    let [x, y, n] = args;
    let mut trace = Trace {
        trap: Bool::or(&[
            f.valid(x).not(),
            f.valid(y).not(),
            n.extract(31, 0).ne(u32v(4)),
        ]),
        events: vec![],
        replies: vec![],
    };
    let a = f.unpack(x, &mut trace);
    let b = f.unpack(y, &mut trace);
    // Extract the Rust count independently of the width mask used
    // in the adapter. No assumption is made about any other bit.
    let bits = f.width.ilog2();
    let count = n.extract(31 + bits, 32).zero_ext(f.width - bits);
    let right = if f.signed {
        a.bvashr(&count)
    } else {
        a.bvlshr(&count)
    };
    let results = [a.bvand(&b), a.bvor(&b), a.bvxor(&b), a.bvshl(&count), right]
        .map(|value| f.pack(&value, &Bool::from_bool(false), &mut trace));
    let mut imports = f.imports.to_vec();
    let returned = trace.call(
        imports.len(),
        Bool::from_bool(true),
        &[word(4), word((5 << 32) | 4)],
    );
    imports.push(("v", "g", 2));
    let module = Module::with_imports(wasm, &imports);
    let (answer, events) = module.scripted("run", args, &trace.replies);
    let publish = events.last().unwrap();
    let mistakes = results
        .iter()
        .enumerate()
        .map(|(i, v)| publish.word_at((8 * i) as u64).ne(v))
        .collect::<Vec<_>>();
    Bool::or(&[
        trace.counterexample(answer, &events, returned),
        Bool::and(&[publish.enabled.clone(), Bool::or(&mistakes)]),
    ])
    .simplify()
}

#[test]
fn tagged_bitwise_tuples_share_one_pair_of_limbs_and_a_wrapping_distance() {
    use wasmparser::{Operator as W, Parser, Payload};
    for f in FORMATS {
        let t = f.ty;
        let wasm = compile(
            &format!("x:{t},y:{t},n:u32"),
            &format!("({t},{t},{t},{t},{t})"),
            "(x&y,x|y,x^y,x.wrapping_shl(n),x.wrapping_shr(n))",
        );
        let args = ["x", "y", "n"].map(|id| BV::new_const(id, 64));
        require_unsat(
            &format!("{t} bitwise tuple and both wrapping shifts"),
            memory_solver_for(mask_diff(f, &wasm, &args)),
        );
        let mut sites = vec![];
        for section in Parser::new(0).parse_all(&wasm) {
            if let Payload::CodeSectionEntry(body) = section.unwrap() {
                let ops = body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                for pair in ops.windows(2) {
                    if let [(W::I64Const { value }, at), (W::I64And, _)] = pair {
                        if *value == i64::from(f.width - 1) {
                            sites.push(*at);
                        }
                    }
                }
            }
        }
        assert_eq!(sites.len(), 1);
        let mut changed = wasm.clone();
        let at = sites[0];
        assert_eq!(changed[at], 0x42);
        changed[at + 1] ^= 1;
        let sample = [word(256 | f.small), word(f.small), word((1 << 32) | 4)];
        assert_eq!(
            memory_solver_for(mask_diff(f, &changed, &sample)).check(),
            SatResult::Sat
        );
    }
}
