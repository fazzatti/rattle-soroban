//! Compare the emitted guard against subtraction in a wider signed word.
//! No nonnegativity premise on either input, no assumption that an object
//! accessor succeeds, and no requirement on the contents of a failed reply.
use super::*;

#[path = "headroom/contract.rs"]
mod contract;
#[path = "headroom/tagged.rs"]
mod tagged;

fn violation(bytes: &[u8]) -> Bool {
    let f = FORMATS[3];
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    let mut trace = Trace {
        trap: Bool::and(&[f.valid(&x), f.valid(&y)]).not(),
        events: vec![],
        replies: vec![],
    };
    let amount = f.unpack(&y, &mut trace);
    let maximum = word(i64::MAX as u64).concat(word(u64::MAX)).zero_ext(1);
    let remaining = maximum.bvsub(amount.sign_ext(1));
    trace.trap = Bool::or(&[trace.trap, remaining.bvsgt(&maximum)]);

    // A disabled low accessor returns an arbitrary word in this oracle.
    // Full-width ordering must be independent of it when prefixes differ.
    let small = f.immediate(&x);
    let inline = x.extract(63, 8).sign_ext(72);
    let high = trace.call(1, small.not(), std::slice::from_ref(&x));
    let high = small.ite(&inline.extract(127, 64), &high);
    let low = trace.call(
        0,
        Bool::and(&[small.not(), high.eq(remaining.extract(127, 64))]),
        std::slice::from_ref(&x),
    );
    let balance = small.ite(&inline, &high.concat(low));
    let fits = flag(balance.sign_ext(1).bvsle(&remaining), 64);
    // Neither a boxed maximum, a boxed difference nor obj_cmp is needed.
    let m = Module::with_imports(bytes, &f.imports[..2]);
    let (actual, events) = m.scripted("run", &[x, y], &trace.replies);
    trace.counterexample(actual, &events, fits)
}

fn replay(bytes: &[u8], pairs: &[(i128, i128)]) -> Vec<Option<i64>> {
    use wasmi::{Caller, Engine, Linker, Store};
    const X: i64 = (1 << 32) | 69;
    const Y: i64 = (3 << 32) | 69;
    let encode = |v: i128, object: i64| {
        if (-(1i128 << 55)..(1i128 << 55)).contains(&v) {
            ((v as i64) << 8) | 11
        } else {
            object
        }
    };
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::<[i128; 2]>::new(&engine);
    for (name, shift) in [("7", 0), ("8", 64)] {
        linker
            .func_wrap(
                "i",
                name,
                move |caller: Caller<'_, [i128; 2]>, handle: i64| {
                    let index = match handle {
                        X => 0,
                        Y => 1,
                        _ => panic!("unexpected i128 object {handle}"),
                    };
                    (caller.data()[index] >> shift) as i64
                },
            )
            .unwrap();
    }
    let mut store = Store::new(&engine, [0i128; 2]);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, "run")
        .unwrap();
    pairs
        .iter()
        .map(|&(x, y)| {
            *store.data_mut() = [x, y];
            run.call(&mut store, (encode(x, X), encode(y, Y))).ok()
        })
        .collect()
}

#[test]
fn checked_headroom_has_exact_signed_order_and_failure_prefixes() {
    let bytes = compile("x:i128,y:i128", "bool", "x <= i128::MAX - y");
    unsat("checked signed headroom", violation(&bytes));
    let max = i128::MAX;
    let low_bit = 1i128 << 63;
    let pairs = [
        (max, 0),
        (max - 1, 1),
        (max, 1),
        (0, max),
        (1, max),
        (-1, max),
        (i128::MIN, max),
        (i128::MIN, -1),
        (0, i128::MIN),
        (low_bit, max - low_bit),
        (low_bit, max - low_bit + 1),
        (low_bit - 1, max - low_bit),
        (1, 2),
    ];
    let expected = pairs
        .iter()
        .map(|&(x, y)| max.checked_sub(y).map(|r| i64::from(x <= r)))
        .collect::<Vec<_>>();
    assert_eq!(replay(&bytes, &pairs), expected);
}

#[test]
fn strict_low_comparison_loses_exact_capacity() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = compile("x:i128,y:i128", "bool", "x <= i128::MAX - y");
    let mut sites = vec![];
    for payload in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for operation in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I64LeU, at) = operation.unwrap() {
                    sites.push(at);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let at = sites[0];
    assert_eq!(bytes[at], 0x58);
    bytes[at] = 0x54; // i64.le_u -> i64.lt_u
    assert_eq!(solver_for(violation(&bytes)).check(), SatResult::Sat);
    assert_eq!(replay(&bytes, &[(i128::MAX, 0)]), [Some(0)]);
}
