//! Single-comparison exports with the ordinary object comparator. Prove
//! the signed immediate result and the exact host trace on the boxed path.
//! Constructor and comparator replies are independent, including failures.
use super::*;

fn violation(bytes: &[u8], op: &str) -> Bool {
    let f = FORMATS[3];
    let x = BV::new_const("x", 64);
    let mut trace = Trace {
        trap: f.valid(&x).not(),
        events: vec![],
        replies: vec![],
    };
    let small = f.immediate(&x);
    let value = x.extract(63, 8).sign_ext(72);
    let max = word(i64::MAX as u64).concat(word(u64::MAX));

    // Both imports are disabled for immediates and rejected arguments.
    // A constructor trap must suppress obj_cmp. Otherwise forward the
    // exact handle, even when its bits happen to equal the input's.
    let handle = trace.call(0, small.not(), &[max.extract(127, 64), max.extract(63, 0)]);
    let order = trace.call(1, small.not(), &[x.clone(), handle]);
    let (direct, boxed) = match op {
        "<" => (value.bvslt(&max), order.bvslt(word(0))),
        "==" => (value.eq(&max), order.eq(word(0))),
        _ => unreachable!(),
    };
    let expected = flag(small.ite(&direct, &boxed), 64);
    let module = Module::with_imports(bytes, &[("i", "6", 2), ("x", "0", 2)]);
    let (out, events) = module.scripted("run", &[x], &trace.replies);
    trace.counterexample(out, &events, expected)
}

#[test]
fn signed_ceiling_preserves_the_result_and_each_failure_prefix() {
    for op in ["<", "=="] {
        let expr = format!("x {op} i128::MAX");
        let bytes = compile("x:i128", "bool", &expr);
        unsat(&expr, violation(&bytes, op));
    }
}

#[test]
fn a_wrong_immediate_answer_has_a_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = compile("x:i128", "bool", "x < i128::MAX");
    let mut sites = vec![];
    for item in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            for window in ops.windows(5) {
                if let [(Operator::I64Const { value: 11 }, _), (Operator::I64Eq, _), (Operator::If { .. }, _), (Operator::I64Const { value: 1 }, at), (Operator::Else, _)] =
                    window
                {
                    sites.push(*at);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let at = sites[0];
    assert_eq!(&bytes[at..at + 2], &[0x42, 1]);
    bytes[at + 1] = 0; // Keep the Wasm well typed, but return false for every immediate.
    assert_eq!(solver_for(violation(&bytes, "<")).check(), SatResult::Sat);
}
