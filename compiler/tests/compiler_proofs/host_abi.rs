//! Independent symbolic forwarding checks for the full production catalog.
//! Treat each host call, including numeric accessors, as an opaque word
//! or a trap. No host implementation or compiler proof metadata is used.
use super::{ledger::mismatch, wasm::Reply, *};
use soroban_env_common::Tag;
use std::collections::{BTreeMap, BTreeSet};
use wasmparser::{ExternalKind, Operator, Parser, Payload};

#[path = "../support/catalog.rs"]
mod sdk;

struct Catalog<'a> {
    module: Module<'a>,
    imports: BTreeMap<&'static str, usize>,
}

impl<'a> Catalog<'a> {
    fn parse(bytes: &'a [u8]) -> Self {
        // Import positions are private to the module. Bind each by its
        // actual module/field pair and get the required arity from the SDK.
        let mut names = BTreeMap::new();
        let mut exports = BTreeSet::new();
        for (i, &(ns, field, id, args, _)) in sdk::API.iter().enumerate() {
            if ns != "t" {
                assert!(names.insert((ns, field), (id, args.len())).is_none());
                exports.insert(format!("h{i}"));
            }
        }
        assert_eq!(names.len(), 200);
        let mut imports = BTreeMap::new();
        let mut signatures = vec![];
        for section in Parser::new(0).parse_all(bytes) {
            match section.unwrap() {
                Payload::ImportSection(items) => {
                    for item in items {
                        let item = item.unwrap();
                        let key = (item.module, item.name);
                        let (id, argc) =
                            names.remove(&key).expect("unexpected or duplicate import");
                        assert!(imports.insert(id, signatures.len()).is_none());
                        signatures.push((key.0, key.1, argc));
                    }
                }
                Payload::ExportSection(items) => {
                    for item in items {
                        let item = item.unwrap();
                        if item.kind == ExternalKind::Func {
                            assert!(exports.remove(item.name), "unexpected export {}", item.name);
                        }
                    }
                }
                _ => {}
            }
        }
        assert!(exports.is_empty() && names.is_empty());
        Self {
            module: Module::forwarding(bytes, &signatures),
            imports,
        }
    }

    fn check(&self, i: usize) -> Claim {
        let (_, _, id, types, result) = sdk::API[i];
        let inputs: Vec<_> = (0..types.len())
            .map(|n| BV::new_const(format!("arg{n}"), 64))
            .collect();
        let valid = Bool::and(
            &types
                .iter()
                .zip(&inputs)
                .map(|(ty, x)| accepts(ty, x))
                .collect::<Vec<_>>(),
        );
        let mut trace = Trace {
            catalog: self,
            live: valid,
            calls: vec![],
            replies: vec![],
        };
        let args: Vec<_> = types
            .iter()
            .zip(&inputs)
            .map(|(ty, x)| trace.argument(ty, x))
            .collect();
        let output = match id {
            "symbol_len" => {
                let x = &args[0];
                let short = small(x, Tag::SymbolSmall);
                let host = trace.request(id, &args, short.not());
                // Count six-bit groups up to and including the highest
                // occupied group. Include the two unused payload bits so
                // even noncanonical words with this tag are checked.
                let mut length = u32v(0);
                for n in 0..10 {
                    length = x
                        .extract(63, 8 + n * 6)
                        .ne(BV::from_u64(0, 56 - n * 6))
                        .ite(&u32v(n + 1), &length);
                }
                short.ite(&length.concat(u32v(Tag::U32Val as u32)), &host)
            }
            "get_address_from_muxed_address" => {
                let plain = tagged(&args[0], Tag::AddressObject);
                let host = trace.request(id, &args, plain.not());
                plain.ite(&args[0], &host)
            }
            _ => {
                let answer = trace.call(id, &args);
                match result {
                    "u64" => trace.call("obj_from_u64", &[answer]),
                    "i64" => trace.call("obj_from_i64", &[answer]),
                    _ => answer,
                }
            }
        };

        let export = format!("h{i}");
        let (out, events) = self.module.scripted(&export, &inputs, &trace.replies);
        assert_eq!(events.len(), trace.calls.len());
        let mut violations = vec![inequivalence(
            out,
            Outcome {
                word: output,
                trap: trace.live.not(),
            },
        )];
        for (event, (guard, args)) in events.iter().zip(&trace.calls) {
            violations.push(mismatch(event, guard, args));
        }
        Claim {
            inputs,
            export,
            wrong: Bool::or(&violations),
            reachable: Bool::and(&[
                trace.live,
                Bool::and(&trace.calls.into_iter().map(|c| c.0).collect::<Vec<_>>()),
            ]),
            replies: trace.replies,
        }
    }
}

struct Claim {
    inputs: Vec<BV>,
    export: String,
    wrong: Bool,
    reachable: Bool,
    replies: Vec<Reply>,
}

fn tagged(x: &BV, tag: Tag) -> Bool {
    x.extract(31, 0).eq(u32v(tag as u32))
}

fn small(x: &BV, tag: Tag) -> Bool {
    x.extract(7, 0).eq(BV::from_u64(tag as u64, 8))
}

// The catalog crosses the contract boundary in public source types.
// A raw ExecutableTagObject is exposed as Val. The host checks opaque
// handles, storage selectors and payload validity beyond the guest tags.
fn accepts(ty: &str, x: &BV) -> Bool {
    use Tag::*;
    let either = |immediate, object| Bool::or(&[small(x, immediate), tagged(x, object)]);
    match ty {
        "Val" | "ExecutableTagObject" => Bool::from_bool(true),
        "Error" => small(x, Error),
        "U32Val" | "StorageType" | "ContractTtlExtension" => tagged(x, U32Val),
        "U64Val" | "U64Object" | "u64" => either(U64Small, U64Object),
        "I64Object" | "i64" => either(I64Small, I64Object),
        "TimepointObject" => either(TimepointSmall, TimepointObject),
        "DurationObject" => either(DurationSmall, DurationObject),
        "U128Object" => either(U128Small, U128Object),
        "I128Object" => either(I128Small, I128Object),
        "U256Object" | "U256Val" => either(U256Small, U256Object),
        "I256Object" | "I256Val" => either(I256Small, I256Object),
        "Symbol" | "SymbolObject" => either(SymbolSmall, SymbolObject),
        "AddressObject" => tagged(x, AddressObject),
        "MuxedAddressObject" => {
            Bool::or(&[tagged(x, AddressObject), tagged(x, MuxedAddressObject)])
        }
        "BytesObject" => tagged(x, BytesObject),
        "MapObject" => tagged(x, MapObject),
        "StringObject" => tagged(x, StringObject),
        "VecObject" => tagged(x, VecObject),
        _ => panic!("unmodeled SDK type {ty}"),
    }
}

struct Trace<'a> {
    catalog: &'a Catalog<'a>,
    live: Bool,
    calls: Vec<(Bool, Vec<BV>)>,
    replies: Vec<Reply>,
}

impl Trace<'_> {
    fn request(&mut self, id: &str, args: &[BV], when: Bool) -> BV {
        let n = self.calls.len();
        let answer = BV::new_const(format!("answer{n}"), 64);
        let trap = Bool::new_const(format!("fail{n}"));
        self.replies.push(Reply {
            import: self.catalog.imports[id],
            word: answer.clone(),
            trap: trap.clone(),
        });
        self.calls
            .push((Bool::and(&[self.live.clone(), when.clone()]), args.to_vec()));
        self.live = Bool::and(&[self.live.clone(), Bool::or(&[when.not(), trap.not()])]);
        answer
    }

    fn call(&mut self, id: &str, args: &[BV]) -> BV {
        self.request(id, args, Bool::from_bool(true))
    }

    fn argument(&mut self, ty: &str, x: &BV) -> BV {
        // Numeric object parameters have a public numeric type in the
        // probe. Reconstruct its mathematical bit pattern and then give
        // the object constructor the most significant word first.
        let (name, bits, signed) = match ty {
            "StorageType" | "ContractTtlExtension" => return x.extract(63, 32).zero_ext(32),
            "u64" | "U64Object" => ("u64", 64, false),
            "i64" | "I64Object" => ("i64", 64, true),
            "TimepointObject" => ("timepoint", 64, false),
            "DurationObject" => ("duration", 64, false),
            "U128Object" => ("u128", 128, false),
            "I128Object" => ("i128", 128, true),
            "U256Object" => ("u256", 256, false),
            "I256Object" => ("i256", 256, true),
            _ => return x.clone(),
        };
        let object = x
            .extract(7, 0)
            .bvuge(BV::from_u64(Tag::ObjectCodeLowerBound as u64 + 1, 8));
        let payload = x.extract(63, 8);
        let immediate = if signed {
            payload.sign_ext(bits - 56)
        } else {
            payload.zero_ext(bits - 56)
        };
        let (constructor, accessors) = match name {
            "timepoint" | "duration" => (
                format!("{name}_obj_from_u64"),
                vec![format!("{name}_obj_to_u64")],
            ),
            _ if bits == 64 => (format!("obj_from_{name}"), vec![format!("obj_to_{name}")]),
            _ => {
                let parts = if bits == 128 {
                    vec!["lo64", "hi64"]
                } else {
                    vec!["lo_lo", "lo_hi", "hi_lo", "hi_hi"]
                };
                (
                    format!("obj_from_{name}_pieces"),
                    parts.iter().map(|p| format!("obj_to_{name}_{p}")).collect(),
                )
            }
        };
        let full = accessors
            .iter()
            .map(|id| self.request(id, std::slice::from_ref(x), object.clone()))
            .reduce(|lo, hi| hi.concat(lo))
            .unwrap();
        let number = object.ite(&full, &immediate);
        if matches!(ty, "u64" | "i64") {
            return number;
        }
        let words: Vec<_> = (0..bits / 64)
            .rev()
            .map(|n| number.extract(64 * n + 63, 64 * n))
            .collect();
        self.call(&constructor, &words)
    }
}

#[test]
fn production_host_requests_returns_and_failure_paths() {
    let bytes = compile_unverified(&sdk::catalog().0).unwrap().wasm;
    let catalog = Catalog::parse(&bytes);
    for (i, &(ns, _, name, _, _)) in sdk::API.iter().enumerate() {
        if ns != "t" {
            let claim = catalog.check(i);
            // Exercise every helper and the target import on the same
            // nontrapping symbolic path to rule out vacuous guards.
            assert_eq!(
                solver_for(claim.reachable).check(),
                SatResult::Sat,
                "{name}"
            );
            unsat(&format!("host::{name}"), claim.wrong);
        }
    }
}

// Locate the operands in the emitted wrappers, without consulting a layout
// from the compiler. All three selected immediates use a one-byte encoding.
fn mutations(bytes: &[u8], put: usize) -> (Vec<u8>, Vec<u8>) {
    let mut exchange = bytes.to_vec();
    let mut wrong_tag = bytes.to_vec();
    let mut changed = (0, 0);
    for section in Parser::new(0).parse_all(bytes) {
        let Payload::CodeSectionEntry(body) = section.unwrap() else {
            continue;
        };
        let mut reads = vec![];
        for item in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            let (op, at) = item.unwrap();
            match op {
                Operator::LocalGet { local_index: 0 | 1 } => reads.push(at + 1),
                Operator::Call { function_index } if function_index as usize == put => {
                    // Inlined storage requests can follow the argument
                    // validators. Mutate just the final adjacent operands.
                    let &[.., key, value] = reads.as_slice() else {
                        panic!("unexpected put adapter")
                    };
                    assert_eq!(value, key + 2);
                    assert_eq!((bytes[key], bytes[value]), (0, 1));
                    exchange.swap(key, value);
                    changed.0 += 1;
                }
                Operator::I32Const { value: 4 } => {
                    assert_eq!(bytes[at + 1], 4);
                    wrong_tag[at + 1] = 5;
                    changed.1 += 1;
                }
                _ => {}
            }
        }
    }
    assert_eq!(changed, (1, 1));
    (exchange, wrong_tag)
}

// Record the exact request or prove that Wasmi traps before it. Only
// put_contract_data may run here, and it acknowledges with Void.
fn replay(bytes: &[u8], export: &str, put: usize, inputs: [i64; 3]) -> Option<[i64; 3]> {
    use wasmi::{Engine, Linker, Store, TrapCode, Val};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::<Option<[i64; 3]>>::new(&engine);
    for (index, import) in module.imports().enumerate() {
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut caller, args, out| {
                    assert_eq!(index, put);
                    let request = std::array::from_fn(|n| args[n].i64().unwrap());
                    assert!(caller.data_mut().replace(request).is_none());
                    out[0] = Val::I64(2);
                    Ok(())
                },
            )
            .unwrap();
    }
    let mut store = Store::new(&engine, None);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, export)
        .unwrap();
    match run.call(&mut store, inputs.into()) {
        Ok(reply) => {
            assert_eq!(reply, 2);
            assert!(store.data().is_some());
        }
        Err(trap) => {
            assert_eq!(trap.as_trap_code(), Some(TrapCode::UnreachableCodeReached));
            assert!(store.data().is_none());
        }
    }
    *store.data()
}

#[test]
fn changed_ledger_operands_and_invalid_selector_tags_have_replayable_witnesses() {
    let bytes = compile_unverified(&sdk::catalog().0).unwrap().wasm;
    let put = Catalog::parse(&bytes).imports["put_contract_data"];
    let i = sdk::API
        .iter()
        .position(|item| item.2 == "put_contract_data")
        .unwrap();
    let (exchange, wrong_tag) = mutations(&bytes, put);
    for (mutant, swap) in [(exchange, true), (wrong_tag, false)] {
        let claim = Catalog::parse(&mutant).check(i);
        let solver = solver_for(claim.wrong);
        assert_eq!(claim.replies.len(), 1);
        solver.assert(claim.replies[0].trap.not());
        solver.assert(claim.replies[0].word.eq(word(2)));
        solver.assert(tagged(&claim.inputs[0], Tag::U32Val));
        solver.assert(tagged(&claim.inputs[1], Tag::U32Val));
        solver.assert(claim.inputs[2].extract(63, 32).eq(u32v(1)));
        if swap {
            solver.assert(claim.reachable);
        } else {
            // Demand a newly enabled write on a malformed tag.
            solver.assert(claim.reachable.not());
        }
        assert_eq!(solver.check(), SatResult::Sat);
        let model = solver.get_model().unwrap();
        let inputs = std::array::from_fn(|n| {
            model
                .eval(&claim.inputs[n], true)
                .unwrap()
                .as_u64()
                .unwrap() as i64
        });
        let [key, value, selector] = inputs;
        let before = replay(&bytes, &claim.export, put, inputs);
        let after = replay(&mutant, &claim.export, put, inputs);
        if swap {
            assert_ne!(key, value);
            assert_eq!(before, Some([key, value, 1]));
            assert_eq!(after, Some([value, key, 1]));
        } else {
            assert_eq!(selector as u32, Tag::I32Val as u32);
            assert_eq!(before, None);
            assert_eq!(after, Some([key, value, 1]));
        }
    }
}
