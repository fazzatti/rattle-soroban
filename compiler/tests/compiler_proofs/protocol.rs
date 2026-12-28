//! Raw protocol observations for event, nested authorization and deployment
//! fixtures. Only the import names, arities, and reply sorts come from the
//! host protocol. No compiler IR, adapter table, or proof term is used.
use super::ledger::mismatch;
use super::wasm::{Event, Reply};
use super::*;
use wasmparser::{Operator, Parser, Payload};
use z3::ast::Ast;

#[path = "protocol/empty.rs"]
mod empty;
#[path = "protocol/eventmaps.rs"]
mod eventmaps;
#[path = "protocol/factory.rs"]
mod factory;
#[path = "protocol/nested.rs"]
mod nested;
#[path = "protocol/record_buffers.rs"]
mod record_buffers;

fn raw(name: &str) -> BV {
    BV::new_const(name, 64)
}

fn tag(value: &BV, n: u32) -> Bool {
    value.extract(31, 0).eq(u32v(n))
}

fn number(n: u32) -> BV {
    u32v(n).concat(u32v(4))
}

enum Arguments {
    Words(Vec<BV>),
    Symbol(&'static str),
    Lookup(BV, [&'static str; 2]),
    Vector(Vec<BV>),
    Record(Vec<(&'static str, BV)>),
}

// Follow the pointer the guest supplied. These kernels use static offsets.
// A dynamic pointer or an out-of-page scratch range must fail the test.
fn offset(ptr: &BV, len: usize) -> u32 {
    let start = ptr.simplify().as_u64().expect("static offset");
    assert!(start + len as u64 <= 65_536, "out-of-bounds host input");
    start as u32
}

impl Arguments {
    fn violation(&self, event: &Event, enabled: &Bool) -> Bool {
        let mut wrong = vec![];
        let words = |arg: usize, count: usize| {
            let at = offset(&event.args[arg].extract(63, 32), 8 * count);
            (at, number(at))
        };
        let args = match self {
            Self::Words(values) => return mismatch(event, enabled, values),
            Self::Symbol(text) => {
                let at = offset(&event.args[0].extract(63, 32), text.len());
                compare_bytes(event, at, text, &mut wrong);
                vec![number(at), number(text.len() as u32)]
            }
            Self::Lookup(object, keys) => {
                // Symbol lookup and map unpack both use an array of
                // (ptr:u32, len:u32) descriptors. The latter additionally
                // supplies a destination for the raw field words.
                let (at, ptr) = words(1, keys.len());
                for (i, key) in keys.iter().enumerate() {
                    compare_key(event, at, i, key, &mut wrong);
                }
                let mut args = vec![object.clone(), ptr];
                if event.args.len() == 4 {
                    args.push(words(2, keys.len()).1);
                }
                args.push(number(keys.len() as u32));
                args
            }
            Self::Vector(values) => {
                let (values_at, ptr) = words(0, values.len());
                for (i, val) in values.iter().enumerate() {
                    wrong.push(event.word_at(values_at as u64 + i as u64 * 8).ne(val));
                }
                vec![ptr, number(values.len() as u32)]
            }
            Self::Record(fields) => {
                // map_new_from_linear_memory takes a table of (ptr:u32,
                // len:u32) descriptors and a parallel array of Val words.
                let (names_at, names) = words(0, fields.len());
                let (values_at, values) = words(1, fields.len());
                for (i, (key, val)) in fields.iter().enumerate() {
                    compare_key(event, names_at, i, key, &mut wrong);
                    wrong.push(event.word_at(values_at as u64 + i as u64 * 8).ne(val));
                }
                vec![names, values, number(fields.len() as u32)]
            }
        };
        Bool::or(&[
            mismatch(event, enabled, &args),
            Bool::and(&[enabled.clone(), Bool::or(&wrong)]),
        ])
    }
}

fn compare_key(event: &Event, names: u32, index: usize, key: &str, wrong: &mut Vec<Bool>) {
    let descriptor = event.word_at(names as u64 + index as u64 * 8);
    let at = offset(&descriptor.extract(31, 0), key.len());
    wrong.push(descriptor.extract(63, 32).ne(u32v(key.len() as u32)));
    compare_bytes(event, at, key, wrong);
}

fn compare_bytes(event: &Event, at: u32, text: &str, wrong: &mut Vec<Bool>) {
    for (j, byte) in text.bytes().enumerate() {
        let b = event.memory.select(&u32v(at + j as u32)).as_bv().unwrap();
        wrong.push(b.ne(BV::from_u64(byte.into(), 8)));
    }
}

struct Trace {
    live: Bool,
    requests: Vec<(Bool, Arguments)>,
    replies: Vec<Reply>,
}

impl Trace {
    fn new() -> Self {
        Self {
            live: Bool::from_bool(true),
            requests: vec![],
            replies: vec![],
        }
    }

    fn require(&mut self, ok: Bool) {
        self.live = Bool::and(&[self.live.clone(), ok]);
    }

    fn request(&mut self, guard: &Bool, import: usize, args: Arguments, answer: BV) -> BV {
        let trap = Bool::new_const(format!("host_trap_{}", self.replies.len()));
        let enabled = Bool::and(&[self.live.clone(), guard.clone()]);
        self.require(Bool::or(&[guard.not(), trap.not()]));
        self.requests.push((enabled, args));
        self.replies.push(Reply {
            import,
            word: answer.clone(),
            trap,
        });
        answer
    }

    fn call(&mut self, import: usize, args: &[BV], answer: BV) -> BV {
        self.request(
            &Bool::from_bool(true),
            import,
            Arguments::Words(args.to_vec()),
            answer,
        )
    }

    fn allocate(&mut self, import: usize, args: Arguments, kind: u32) -> BV {
        let handle = BV::new_const(format!("handle_{}", self.replies.len()), 32).concat(u32v(kind));
        self.request(&Bool::from_bool(true), import, args, handle)
    }

    fn object(&mut self, import: usize, args: &[BV], kind: u32) -> BV {
        self.allocate(import, Arguments::Words(args.to_vec()), kind)
    }

    fn empty(&mut self, import: usize, kind: u32) -> BV {
        // Empty bulk constructors must supply tagged zero for both the
        // address and the count, even though no memory is read.
        self.object(import, &[number(0), number(0)], kind)
    }

    fn vector(&mut self, import: usize, items: &[BV]) -> BV {
        self.allocate(import, Arguments::Vector(items.to_vec()), 75)
    }

    fn record(&mut self, import: usize, fields: &[(&'static str, BV)]) -> BV {
        self.allocate(import, Arguments::Record(fields.to_vec()), 76)
    }

    fn finish(self, module: &Module<'_>, method: &str, inputs: &[BV], output: BV) -> Claim {
        let (out, events) = module.scripted(method, inputs, &self.replies);
        let mut wrong = vec![inequivalence(
            out,
            Outcome {
                word: output.clone(),
                trap: self.live.not(),
            },
        )];
        for (call, (enabled, args)) in events.iter().zip(&self.requests) {
            wrong.push(args.violation(call, enabled));
        }
        Claim {
            wrong: Bool::or(&wrong),
            success: self.live,
            all_enabled: Bool::and(
                &self
                    .requests
                    .iter()
                    .map(|(on, _)| on.clone())
                    .collect::<Vec<_>>(),
            ),
            inputs: inputs.to_vec(),
            output,
            replies: self.replies,
        }
    }
}

struct Claim {
    wrong: Bool,
    success: Bool,
    all_enabled: Bool,
    inputs: Vec<BV>,
    output: BV,
    replies: Vec<Reply>,
}

impl Claim {
    fn prove(self, name: &str) {
        assert_eq!(solver_for(self.success).check(), SatResult::Sat, "{name}");
        unsat(name, self.wrong);
    }

    // Demand a successful reference path with all imports enabled, then
    // extract all arguments and host replies for concrete replay.
    fn witness(self) -> Witness {
        self.witness_where(Bool::from_bool(true))
    }

    fn witness_where(self, conditions: Bool) -> Witness {
        let solver = solver_for(self.wrong);
        solver.assert(self.success);
        solver.assert(self.all_enabled);
        solver.assert(conditions);
        assert_eq!(solver.check(), SatResult::Sat);
        let model = solver.get_model().unwrap();
        let value = |x: &BV| model.eval(x, true).unwrap().as_u64().unwrap();
        Witness {
            inputs: self.inputs.iter().map(value).collect(),
            output: value(&self.output),
            replies: self
                .replies
                .iter()
                .map(|r| (r.import, value(&r.word)))
                .collect(),
        }
    }
}

struct Witness {
    inputs: Vec<u64>,
    output: u64,
    replies: Vec<(usize, u64)>,
}

struct Observation {
    args: Vec<u64>,
    memory: Vec<u8>,
}

impl Witness {
    // Wasmi runs the original and changed bytes on one Z3 witness. Retain
    // the observed call and memory before any later scratch-buffer reuse.
    fn replay(&self, bytes: &[u8], export: &str, watch: usize) -> Observation {
        let (out, observed) = self.observe(bytes, export, watch, self.replies.len());
        assert_eq!(out, self.output);
        observed
    }

    fn observe(
        &self,
        bytes: &[u8],
        export: &str,
        watch: usize,
        expected_calls: usize,
    ) -> (u64, Observation) {
        use wasmi::{Engine, Linker, Store, Val};
        struct Recorder {
            replies: std::vec::IntoIter<(usize, u64)>,
            seen: usize,
            selected: Option<Observation>,
        }
        let engine = Engine::default();
        let module = wasmi::Module::new(&engine, bytes).unwrap();
        let mut linker = Linker::<Recorder>::new(&engine);
        for (index, import) in module.imports().enumerate() {
            linker
                .func_new(
                    import.module(),
                    import.name(),
                    import.ty().func().unwrap().clone(),
                    move |mut caller, args, out| {
                        if caller.data().seen == watch {
                            let mem = caller.get_export("memory").unwrap().into_memory().unwrap();
                            let memory = mem.data(&caller).to_vec();
                            caller.data_mut().selected = Some(Observation {
                                args: args.iter().map(|a| a.i64().unwrap() as u64).collect(),
                                memory,
                            });
                        }
                        let state = caller.data_mut();
                        state.seen += 1;
                        let (expected, reply) = state.replies.next().unwrap();
                        assert_eq!(index, expected);
                        out[0] = Val::I64(reply as i64);
                        Ok(())
                    },
                )
                .unwrap();
        }
        let mut store = Store::new(
            &engine,
            Recorder {
                replies: self.replies.clone().into_iter(),
                seen: 0,
                selected: None,
            },
        );
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let inputs = self
            .inputs
            .iter()
            .map(|x| Val::I64(*x as i64))
            .collect::<Vec<_>>();
        let mut out = [Val::I64(0)];
        instance
            .get_func(&store, export)
            .unwrap()
            .call(&mut store, &inputs, &mut out)
            .unwrap();
        assert_eq!(store.data().seen, expected_calls);
        (
            out[0].i64().unwrap() as u64,
            store.data_mut().selected.take().unwrap(),
        )
    }
}

// Target the operand in the selected export, leaving the preceding input
// validation intact. The chosen indices are one-byte unsigned LEB values.
fn last_read(bytes: &[u8], name: &str, index: u8) -> usize {
    let mut function = 0;
    let mut export = None;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.unwrap() {
            Payload::ImportSection(imports) => function += imports.count(),
            Payload::ExportSection(exports) => {
                export = Some(
                    exports
                        .into_iter()
                        .map(Result::unwrap)
                        .find(|x| x.name == name)
                        .unwrap()
                        .index,
                );
            }
            Payload::CodeSectionEntry(body) if Some(function) == export => {
                let mut pos = None;
                for op in body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                {
                    let (op, at) = op.unwrap();
                    if matches!(op, Operator::LocalGet { local_index } if local_index == u32::from(index))
                    {
                        assert_eq!(bytes[at + 1], index);
                        pos = Some(at + 1);
                    }
                }
                return pos.expect("missing local operand");
            }
            Payload::CodeSectionEntry(_) => function += 1,
            _ => {}
        }
    }
    panic!("missing export {name}")
}
