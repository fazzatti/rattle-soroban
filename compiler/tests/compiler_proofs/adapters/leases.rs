//! The real lease guest exercises three distinct same-signature imports
//! and one shared adapter converting the tagged extension scope to raw u32.
use super::*;

const SOURCE: &str = include_str!("../../parity/leases/contract.rt");
const IMPORTS: [(&str, &str, usize); 4] =
    [("l", "9", 3), ("l", "c", 3), ("l", "d", 3), ("l", "g", 5)];

const fn count(n: u64) -> u64 {
    (n << 32) | 4
}

struct Lease {
    name: &'static str,
    import: usize,
    scope: Option<u64>,
    target: u64,
}

impl Lease {
    fn args(&self) -> Vec<u64> {
        match self.scope {
            None => vec![count(15_000), count(self.target)],
            Some(scope) => vec![scope, count(60_000), count(100), count(self.target)],
        }
    }

    // A direct forwarder must call the import from the export itself.
    // Read the observed target even for a mutant so Z3 can distinguish
    // same-arity requests with identical arguments and identical replies.
    fn direct(&self, m: &Module<'_>) -> (usize, usize) {
        unique(
            body(m, m.exports[self.name])
                .into_iter()
                .filter_map(|(op, at)| match op {
                    Op::Call { function_index } if (function_index as usize) < m.imports.len() => {
                        Some((function_index as usize, at))
                    }
                    _ => None,
                }),
        )
    }

    fn violation(&self, m: &Module<'_>, input: &BV, abort: &Bool) -> Bool {
        let import = if self.scope.is_some() {
            // The raw selector still needs its conversion. As for every
            // script, the evaluator checks the exact imported function.
            self.import
        } else {
            self.direct(m).0
        };
        let ack = Reply {
            import,
            word: word(2),
            trap: abort.clone(),
        };
        let (out, events) = m.scripted(self.name, std::slice::from_ref(input), &[ack]);
        let valid = input.extract(31, 0).eq(u32v(77));
        let mut args = vec![input.clone()];
        args.extend(self.args().into_iter().map(word));
        Bool::or(&[
            mismatch(&events[0], &valid, &args),
            Bool::and(&[
                events[0].enabled.clone(),
                Bool::from_bool(import != self.import),
            ]),
            inequivalence(
                out,
                Outcome {
                    word: word(2),
                    trap: Bool::or(&[valid.not(), abort.clone()]),
                },
            ),
        ])
    }
}

fn requests() -> [Lease; 6] {
    [
        ("both", 0, None, 30_000),
        ("instance", 1, None, 31_000),
        ("code", 2, None, 32_000),
        ("limit", 3, Some(0), 20_000),
        ("limit_instance", 3, Some(1), 24_000),
        ("limit_code", 3, Some(2), 26_000),
    ]
    .map(|(name, import, scope, target)| Lease {
        name,
        import,
        scope,
        target,
    })
}

#[test]
fn every_export_preserves_the_exact_extension_and_its_trap_guard() {
    let bytes = artifact(SOURCE);
    let m = Module::with_imports(&bytes, &IMPORTS);
    assert_eq!(m.exports.len(), 6);
    let input = BV::new_const("address", 64);
    let abort = Bool::new_const("abort");
    for request in requests() {
        // The target count occurs just once in the program. It must be
        // in the caller even when repeated constants stay out of line.
        let ops = body(&m, m.exports[request.name]);
        assert!(
            ops.iter().any(|(op, _)| matches!(
                op, Op::I64Const { value } if *value as u64 == count(request.target)
            )),
            "missing inline target in {}",
            request.name
        );
        unsat(request.name, request.violation(&m, &input, &abort));
    }
}

fn replay(bytes: &[u8], name: &str, address: u64) -> (usize, Vec<u64>) {
    use wasmi::{Engine, Linker, Store, Val};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::<Option<(usize, Vec<u64>)>>::new(&engine);
    for (index, import) in module.imports().enumerate() {
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut caller, args, out| {
                    let request = args.iter().map(|v| v.i64().unwrap() as u64).collect();
                    assert!(caller.data_mut().replace((index, request)).is_none());
                    out[0] = Val::I64(2);
                    Ok(())
                },
            )
            .unwrap();
    }
    let mut store = Store::new(&engine, None);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance.get_typed_func::<i64, i64>(&store, name).unwrap();
    assert_eq!(run.call(&mut store, address as i64).unwrap(), 2);
    store.data_mut().take().unwrap()
}

#[test]
fn the_host_distinguishes_a_changed_count_and_a_retargeted_forwarder() {
    let bytes = artifact(SOURCE);
    let m = Module::with_imports(&bytes, &IMPORTS);
    let [_, instance, code, ..] = requests();
    let (actual, site) = code.direct(&m);
    assert_eq!(actual, code.import);
    let redirected = retarget(&bytes, site, 0x10, code.import, instance.import);
    let at = unique(
        body(&m, m.exports[code.name])
            .into_iter()
            .filter_map(|(op, at)| {
                matches!(op, Op::I64Const { value } if value as u64 == count(code.target))
                    .then_some(at)
            }),
    );
    let mut changed = bytes.clone();
    // Toggle bit 32 (the low bit of the count) inside the fifth signed
    // LEB byte, preserving both the U32Val tag and the encoding length.
    assert!(bytes[at + 1..at + 5].iter().all(|b| b & 0x80 != 0));
    changed[at + 5] ^= 0x10;
    let inputs = [BV::new_const("address", 64)];
    let abort = Bool::new_const("abort");
    for (other, import, count_delta) in
        [(changed, code.import, 1), (redirected, instance.import, 0)]
    {
        let bad = Module::with_imports(&other, &IMPORTS);
        let wrong = code.violation(&bad, &inputs[0], &abort);
        let [address] = witness(wrong, abort.not(), &inputs);
        assert_eq!(address as u32, 77);
        let expected = |delta| vec![address, count(15_000), count(code.target + delta)];
        assert_eq!(
            replay(&bytes, code.name, address),
            (code.import, expected(0))
        );
        assert_eq!(
            replay(&other, code.name, address),
            (import, expected(count_delta))
        );
    }
}
