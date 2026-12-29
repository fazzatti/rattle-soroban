//! Independently check both SDK error macros on the emitted exports.
//! A trap alone cannot tell an overflowing argument from a contract error.
//! Check exactly when the host is reached and which Error word it sees.
use super::*;
use ledger::mismatch;
use wasm::Reply;
use wasmparser::{Operator, Parser, Payload};

const SOURCE: &str = include_str!("../parity/extensions/contract.rt");

fn disagreement(module: &Module<'_>, export: &str, ok: &BV, raw: &BV) -> Bool {
    let tagged = raw.extract(31, 0).eq(u32v(4));
    let code = raw.extract(63, 32);
    let (args, success, send, payload) = match export {
        "demand" | "reject" => {
            let failure = Bool::and(&[tagged.clone(), ok.eq(word(0))]);
            let success = Bool::and(&[tagged, ok.eq(word(1))]);
            let (send, payload) = if export == "demand" {
                // The assertion evaluates code + 1 only if it fails. On
                // overflow the caller traps before entering the import.
                (
                    Bool::and(&[failure, code.ne(u32v(u32::MAX))]),
                    code.bvadd(u32v(1)),
                )
            } else {
                (failure, code)
            };
            (vec![ok.clone(), raw.clone()], success, send, payload)
        }
        "limit" => (
            vec![raw.clone()],
            Bool::and(&[tagged.clone(), code.bvule(u32v(10))]),
            Bool::and(&[tagged, code.bvugt(u32v(10))]),
            u32v(3), // PriceError::TooLarge
        ),
        _ => unreachable!(),
    };
    // The real import aborts. Also require the generated code to stop
    // if a hypothetical host returns any word in place of the abort.
    let (actual, events) = module.scripted(
        export,
        &args,
        &[Reply {
            import: 0,
            word: BV::new_const("host_return", 64),
            trap: Bool::new_const("host_abort"),
        }],
    );
    let expected = Outcome {
        word: raw.clone(),
        trap: success.not(),
    };
    Bool::or(&[
        inequivalence(actual, expected),
        mismatch(&events[0], &send, &[payload.concat(u32v(3))]),
    ])
}

#[test]
fn both_macros_relay_the_exact_contract_error_only_on_failure() {
    let bytes = artifact(SOURCE);
    let module = extensions_module(&bytes);
    let ok = BV::new_const("ok", 64);
    let raw = BV::new_const("code", 64);
    for export in ["demand", "reject", "limit"] {
        unsat(
            &format!("extensions.{export}"),
            disagreement(&module, export, &ok, &raw),
        );
    }
}

// Drop the lowest code bit while constructing an SDK Error. This still
// produces a well-formed contract error and still traps in both modules.
fn drop_code_bit(bytes: &mut [u8]) {
    let mut offsets = vec![];
    for item in Parser::new(0).parse_all(bytes) {
        let Payload::CodeSectionEntry(body) = item.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .map(Result::unwrap)
            .collect::<Vec<_>>();
        if let [(Operator::LocalGet { local_index: 0 }, _), (
            Operator::I64Const {
                value: -4_294_967_296,
            },
            at,
        ), (Operator::I64And, _), (Operator::I64Const { value: 3 }, _), (Operator::I64Or, _), (Operator::End, _)] =
            ops.as_slice()
        {
            offsets.push(at + 1);
        }
    }
    assert_eq!(offsets.len(), 1, "expected one contract-error adapter");
    let at = offsets[0];
    assert_eq!(&bytes[at..at + 5], &[0x80, 0x80, 0x80, 0x80, 0x70]);
    bytes[at + 4] = 0x60; // signed LEB: -2^32 -> -2^33
}

fn replay(bytes: &[u8], export: &str, ok: u64, raw: u64) -> u64 {
    use wasmi::{Engine, Linker, Store};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::<Vec<u64>>::new(&engine);
    for import in module.imports() {
        let fail = (import.module(), import.name()) == ("x", "5");
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut caller, args, _| {
                    assert!(fail, "unexpected host import");
                    assert_eq!(args.len(), 1);
                    caller.data_mut().push(args[0].i64().unwrap() as u64);
                    Err(wasmi::Error::new("contract error"))
                },
            )
            .unwrap();
    }
    let mut store = Store::new(&engine, Vec::new());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, export)
        .unwrap();
    assert!(run.call(&mut store, (ok as i64, raw as i64)).is_err());
    let [error] = store.data().as_slice() else {
        panic!("expected exactly one failure")
    };
    *error
}

#[test]
fn losing_a_code_bit_is_visible_even_when_both_executions_trap() {
    let original = artifact(SOURCE);
    let mut changed = original.clone();
    drop_code_bit(&mut changed);
    let module = extensions_module(&changed);
    let ok = BV::new_const("ok", 64);
    let raw = BV::new_const("code", 64);
    for export in ["demand", "reject"] {
        let solver = solver_for(disagreement(&module, export, &ok, &raw));
        solver.assert(Bool::new_const("host_abort"));
        assert_eq!(solver.check(), SatResult::Sat);
        let model = solver.get_model().unwrap();
        let eval = |v: &BV| model.eval(v, true).unwrap().as_u64().unwrap();
        let (ok, raw) = (eval(&ok), eval(&raw));
        assert_eq!((ok, raw as u32), (0, 4));
        let code = ((raw >> 32) as u32)
            .checked_add(u32::from(export == "demand"))
            .unwrap();
        assert_eq!(code & 1, 1);
        let exact = (u64::from(code) << 32) | 3;
        assert_eq!(replay(&original, export, ok, raw), exact);
        assert_eq!(replay(&changed, export, ok, raw), exact ^ (1u64 << 32));
    }
}
