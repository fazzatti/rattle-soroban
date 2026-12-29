use super::*;
use wasmi::{Engine, Linker, Module, Store, Val};

struct Case {
    program: Program,
    layout: Layout,
    pool: Pool,
    bodies: Vec<Adapter>,
}

impl Case {
    fn new() -> Self {
        let mut defs = Defs::default();
        defs.storage.insert(
            "slot".into(),
            Slot {
                domain: 1,
                layout: KeyLayout::Tagged("Item".into()),
                keys: vec![Ty::U32],
                value: Ty::U32,
            },
        );
        let get = Call {
            op: Op::Storage("slot".into(), "get".into()),
            args: vec![Ty::U32],
            ret: Ty::U32,
        };
        let ttl = Call {
            op: Op::Storage("slot".into(), "extend_ttl".into()),
            args: vec![Ty::U32, Ty::U32, Ty::U32],
            ret: Ty::Void,
        };
        let mut layout = Layout::default();
        let mut pool = Pool::default();
        layout.intern(Helper::Typed(get.clone()));
        layout.intern(Helper::Typed(ttl.clone()));
        let mut bodies = vec![];
        for c in [&get, &ttl] {
            let argc = c.args.len() as u32;
            let mut body = Body::new(&mut pool, &mut layout, &defs, argc);
            body.adapter(c);
            bodies.push(body.finish(argc));
        }
        assert_eq!(
            pool.hosts,
            [
                "has_contract_data",
                "get_contract_data",
                "extend_contract_data_ttl"
            ]
        );
        let mut vector = Body::new(&mut pool, &mut layout, &defs, 2);
        vector.new_vector(2);
        bodies.push(vector.finish(2));
        let method = Method {
            name: "read".into(),
            locals: vec![Ty::U32, Ty::U32],
            code: vec![
                Step::Get(0),
                Expr::literal(Ty::U32, 5).code.remove(0),
                Expr::literal(Ty::U32, 100).code.remove(0),
                Step::Call(ttl),
                Step::Drop,
                Step::Get(0),
                Step::Call(get),
            ],
            rules: vec![],
            iteration: None,
            #[cfg(feature = "compiler")]
            sum_source: None,
        };
        Self {
            program: Program {
                defs,
                methods: vec![method],
            },
            layout,
            pool,
            bodies,
        }
    }

    fn code(&mut self) -> &mut Code {
        &mut self.program.methods[0].code
    }

    fn apply(&mut self) {
        install(
            &self.program,
            &self.layout,
            &self.pool.hosts,
            &mut self.bodies,
            &[linear::Space::default()],
        );
    }
}

#[test]
fn only_a_complete_window_in_every_arm_can_change_a_shared_getter() {
    let mut f = Case::new();
    let code = f.code().clone();
    *f.code() = vec![Step::If(vec![Step::Block(code.clone())], code)];
    f.layout.uses[0] = 2;
    f.apply();
    assert_eq!(f.bodies[0].checks, [(2, 2)]);
    assert!(matches!(
        &f.bodies[0].ops[..],
        [K(_), G(0), I::Call(2), K(1), I::Call(1), I::LocalSet(1), ..]
    ));
    assert!(matches!(
        &f.bodies[1].ops[..],
        [K(_), G(0), I::Call(2), K(1), G(1), G(2), I::Call(2)]
    ));
    assert_eq!(f.bodies[1].checks, [(2, 2)]);

    let reject = |edit: fn(&mut Case)| {
        let mut f = Case::new();
        edit(&mut f);
        let n = f.bodies[0].ops.len();
        f.apply();
        assert_eq!(f.bodies[0].ops.len(), n);
    };
    reject(|f| f.code()[5] = Step::Get(1));
    reject(|f| f.code()[1] = Step::Invoke("limit".into()));
    reject(|f| f.code().insert(5, Step::Invoke("external".into())));
    reject(|f| f.code().insert(5, Step::Set(0)));
    reject(|f| {
        f.code().insert(
            5,
            Step::Call(Call {
                op: Op::Storage("slot".into(), "remove".into()),
                args: vec![Ty::U32],
                ret: Ty::Void,
            }),
        )
    });
    reject(|f| {
        let read = f.code().split_off(5);
        f.code().push(Step::While(vec![], read));
    });
    reject(|f| {
        let other = f.code()[5..].to_vec();
        let good = f.code().clone();
        *f.code() = vec![Step::If(good, other)];
        f.layout.uses[0] = 2;
    });
    reject(|f| {
        f.code()[0] = Step::Drop;
        f.code()[5] = Step::Drop;
    });
    reject(|f| f.program.methods[0].locals[0] = Ty::I32);
    reject(|f| f.program.defs.storage.get_mut("slot").unwrap().domain = 2);
    reject(|f| f.program.defs.storage.get_mut("slot").unwrap().layout = KeyLayout::Direct);
    reject(|f| f.layout.uses[0] += 1);
    reject(|f| f.layout.helpers[2] = Helper::Vector(1));
    reject(|f| f.bodies.truncate(2));
    reject(|f| f.bodies[2].checks.push((0, 0)));
    reject(|f| f.bodies[0].dynamic.push(0));
    reject(|f| f.bodies[0].checks.clear());
    reject(|f| f.bodies[1].ops[0] = K(14));
    reject(|f| f.bodies[1].ops[3] = K(0));
    reject(|f| f.bodies[1].ops[4] = G(2));
    reject(|f| f.bodies[0].ops[9] = I::Return);
    reject(|f| f.bodies[0].ops[12] = K(0));
    reject(|f| f.pool.hosts[0] = "get_contract_data");
    reject(|f| f.pool.hosts[1] = "has_contract_data");
    reject(|f| f.pool.hosts[2] = "extend_contract_data_ttl_v2");
}

#[test]
fn prepared_ttl_requires_the_exact_unrelocated_key_projection() {
    let mut p = crate::soroban::build(
        r"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{contract, contractimpl, contracttype, Env};
        #[contracttype] enum Key { Item(u32) }
        #[contract] pub struct Registry;
        #[contractimpl] impl Registry {
            pub fn read(env: Env, id: u32) -> u32 {
                let key = Key::Item(id);
                let store = env.storage().persistent();
                store.extend_ttl(&key, 5, 100);
                store.get::<_, u32>(&key).unwrap()
            }
        }",
    )
    .unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    let mut spaces = linear::Space::plans(&p);
    linear::Space::prepare_writebacks(&p, &mut spaces);
    linear::Space::plan_records(&p, &mut spaces);
    let run = |edit: fn(&mut Adapter)| {
        let mut layout = Layout::default();
        let mut pool = Pool::default();
        let mut bodies = Vec::new();
        for step in &p.methods[0].code {
            let Step::Call(c) = step else { continue };
            if !matches!(c.op, Op::Field(_) | Op::Storage(..)) {
                continue;
            }
            let helper = spaces[0].helper(c);
            let argc = helper.argc() as u32;
            if (layout.intern(helper.clone()) as usize) < bodies.len() {
                continue;
            }
            let mut body = Body::new(&mut pool, &mut layout, &p.defs, argc);
            match helper {
                Helper::Buffer(_) => body.buffer(c).unwrap(),
                Helper::Keyed(_) => body.prepared_key(c).unwrap(),
                _ => panic!("expected a prepared key for {c:?}"),
            }
            bodies.push(body.finish(argc));
        }
        assert_eq!(layout.uses, [2, 1, 1]);
        assert_eq!(pool.hosts, [TTL, HAS, GET]);
        assert!(matches!(bodies[0].ops.as_slice(), [G(0)]));
        edit(&mut bodies[0]);
        install(&p, &layout, &pool.hosts, &mut bodies, &spaces);
        bodies.pop().unwrap()
    };
    let direct = run(|_| {});
    assert!(matches!(
        direct.ops.as_slice(),
        [G(0), K(1), I::Call(2), ..]
    ));

    // A transformed projection or one patched at emission cannot witness
    // equality of the key passed to both host operations.
    let reject = |edit: fn(&mut Adapter)| {
        let guarded = run(edit);
        assert!(matches!(
            guarded.ops.as_slice(),
            [
                G(0),
                I::LocalSet(1),
                G(1),
                K(1),
                I::Call(1),
                I::I64Eqz,
                I::If(Block::Empty),
                I::Unreachable,
                I::End,
                G(1),
                K(1),
                I::Call(2),
                ..
            ]
        ));
    };
    reject(|b| b.ops[0] = K(4));
    reject(|b| b.checks.push((0, 1)));
    reject(|b| b.dynamic.push(0));
}

fn symbol(s: &str) -> i64 {
    soroban_env_common::Symbol::try_from_small_str(s)
        .unwrap()
        .to_val()
        .get_payload() as i64
}

const HAS: &str = "has_contract_data";
const TTL: &str = "extend_contract_data_ttl";
const GET: &str = "get_contract_data";

#[derive(Default)]
struct Ledger {
    keys: Vec<Vec<i64>>,
    trace: Vec<(&'static str, i64, Vec<i64>)>,
    limits: Option<(i64, i64)>,
    value: i64,
    absent: bool,
    reject_extension: bool,
}

impl Ledger {
    fn vector(&mut self, words: Vec<i64>) -> i64 {
        let handle = self.keys.len() as i64;
        self.keys.push(words);
        (handle << 33) | 75
    }

    fn key(&self, word: i64) -> Vec<i64> {
        if word as u32 == 75 {
            self.keys[(word as u64 >> 33) as usize].clone()
        } else {
            vec![word]
        }
    }
}

fn link(engine: &Engine, module: &Module) -> Linker<Ledger> {
    let mut linker = Linker::<Ledger>::new(engine);
    for i in module.imports() {
        let name = host::IMPORTS
            .iter()
            .find(|h| (h.1, h.2) == (i.module(), i.name()))
            .unwrap()
            .0;
        linker
            .func_new(
                i.module(),
                i.name(),
                i.ty().func().unwrap().clone(),
                move |mut c, args, out| {
                    let raw = |i: usize| args[i].i64().unwrap();
                    if matches!(name, HAS | TTL | GET) {
                        let key = c.data().key(raw(0));
                        c.data_mut().trace.push((name, raw(1), key));
                    }
                    let value = match name {
                        "vec_new" => c.data_mut().vector(vec![]),
                        "vec_new_from_linear_memory" => {
                            let base = (raw(0) as u64 >> 32) as usize;
                            let len = (raw(1) as u64 >> 32) as usize;
                            let mut words = vec![];
                            for index in 0..len {
                                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                                let mut bytes = [0; 8];
                                memory.read(&c, base + index * 8, &mut bytes).unwrap();
                                words.push(i64::from_le_bytes(bytes));
                            }
                            c.data_mut().vector(words)
                        }
                        "vec_push_back" => {
                            let mut words = c.data().key(raw(0));
                            words.push(raw(1));
                            c.data_mut().vector(words)
                        }
                        "vec_insert" => {
                            let mut words = c.data().key(raw(0));
                            assert_eq!(raw(1), u32val(words.len()));
                            words.push(raw(2));
                            c.data_mut().vector(words)
                        }
                        "bytes_new_from_linear_memory" => 72,
                        "deserialize_from_bytes" | "symbol_new_from_linear_memory" => 74,
                        HAS => i64::from(!c.data().absent),
                        TTL => {
                            c.data_mut().limits = Some((raw(2), raw(3)));
                            if c.data().reject_extension {
                                return Err(wasmi::Error::new("extension rejected"));
                            }
                            2
                        }
                        GET if raw(1) == 2 => u32val(1),
                        GET => c.data().value,
                        "fail_with_error" => return Err(wasmi::Error::new("explicit assertion")),
                        _ => panic!("unexpected host call {name}"),
                    };
                    out[0] = Val::I64(value);
                    Ok(())
                },
            )
            .unwrap();
    }
    linker
}

// Corrupt a real post-extension getter with a same-signature host call.
// The module remains valid Wasm, but the exact replay must fail.
fn corrupt(mut p: Program, bytes: Vec<u8>, module: &Module, engine: &Engine) {
    use wasmparser::{Operator, Parser, Payload};
    let import = |name| {
        module
            .imports()
            .position(|i| (i.module(), i.name()) == ("l", name))
            .unwrap() as u32
    };
    let (has, get, extend) = (import("0"), import("1"), import("7"));
    // In the CPU profile the TTL helper can remain out of line.
    // Only a wrapper whose sole call is this extension qualifies.
    let mut extensions = std::collections::BTreeSet::from([extend]);
    let mut id = module.imports().count() as u32;
    for item in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            let calls = body
                .get_operators_reader()
                .unwrap()
                .into_iter()
                .filter_map(|op| match op.unwrap() {
                    Operator::Call { function_index } => Some(function_index),
                    _ => None,
                })
                .collect::<Vec<_>>();
            if calls == [extend] {
                extensions.insert(id);
            }
            id += 1;
        }
    }
    for item in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = item.unwrap() else {
            continue;
        };
        let mut extended = false;
        for step in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            let (op, at) = step.unwrap();
            if let Operator::Call { function_index } = op {
                if extended && function_index == get {
                    assert!(has < 128 && get < 128);
                    let mut changed = bytes.clone();
                    changed[at + 1] = has as u8;
                    Module::new(engine, &changed[..]).unwrap();
                    assert!(lift::decode(&mut p, &changed).is_err());
                    return;
                }
                extended = extensions.contains(&function_index);
            }
        }
    }
    panic!("no adjacent TTL and get imports");
}

#[test]
fn real_keys_keep_ttl_get_and_decode_in_order() {
    for source in [
        include_str!("../../../examples/collectible/collectible.rt"),
        include_str!("../../../examples/rwa/rwa.rt"),
    ] {
        for goal in [
            crate::OptimizationGoal::Cpu,
            crate::OptimizationGoal::Memory,
        ] {
            let mut p = crate::soroban::build(source).unwrap();
            frontend::constants::simplify(&mut p);
            forward_rows(&mut p);
            p.defs.optimization = goal;
            let original = p.methods.clone();
            let bytes = emit(&p).unwrap();
            lift::decode(&mut p, &bytes).unwrap();
            for (m, before) in p.methods.iter().zip(original) {
                assert_eq!(m.code, before.code);
            }
            let engine = Engine::default();
            let module = Module::new(&engine, &bytes[..]).unwrap();
            let linker = link(&engine, &module);
            let call = |method: &str, arg, value, absent, reject_extension| {
                let mut store = Store::new(
                    &engine,
                    Ledger {
                        value,
                        absent,
                        reject_extension,
                        ..Default::default()
                    },
                );
                let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
                let f = instance.get_typed_func::<i64, i64>(&store, method).unwrap();
                let result = f.call(&mut store, arg);
                (result, store.into_data())
            };
            if p.defs.functions.contains_key("owner_of") {
                let id = u32val(42);
                let key = vec![symbol("Owner"), id];
                let trace = [(HAS, 1, key.clone()), (TTL, 1, key.clone()), (GET, 1, key)];
                let (result, state) = call("owner_of", id, 77, false, false);
                assert_eq!(result.unwrap(), 77);
                assert_eq!(state.trace, trace);
                assert_eq!(state.limits, Some((u32val(501_120), u32val(518_400))));
                let (result, state) = call("owner_of", id, 77, true, false);
                // The host escalates the raw contract error on frame exit.
                assert_eq!(result.unwrap(), (200_i64 << 32) | 3);
                assert_eq!(state.trace, trace[..1]);
                let (result, state) = call("owner_of", id, 77, false, true);
                assert!(result
                    .unwrap_err()
                    .to_string()
                    .contains("extension rejected"));
                assert_eq!(state.trace, trace[..2]);
                let (result, state) = call("owner_of", id, u32val(7), false, false);
                assert!(result.is_err());
                assert_eq!(state.trace, trace);
                let (result, state) = call("get_token_id", u32val(0), id, false, false);
                assert_eq!(result.unwrap(), id);
                let supply = vec![symbol("Supply")];
                let key = vec![74, u32val(0)];
                assert_eq!(
                    state.trace,
                    [
                        (HAS, 2, supply.clone()),
                        (GET, 2, supply),
                        (TTL, 1, key.clone()),
                        (GET, 1, key)
                    ]
                );
                assert_eq!(state.limits, Some((u32val(501_120), u32val(518_400))));
                corrupt(p, bytes, &module, &engine);
            } else {
                let role = symbol("USER");
                let admin = symbol("ADMIN");
                let key = vec![symbol("RoleAdmin"), role];
                let (result, state) = call("get_role_admin", role, admin, false, false);
                assert_eq!(result.unwrap(), admin);
                assert_eq!(
                    state.trace,
                    [
                        (HAS, 1, key.clone()),
                        (TTL, 1, key.clone()),
                        (GET, 1, key.clone())
                    ]
                );
                assert_eq!(state.limits, Some((u32val(1_537_920), u32val(1_555_200))));
                let (result, state) = call("get_role_admin", role, admin, true, false);
                assert_eq!(result.unwrap(), 2);
                assert_eq!(state.trace, [(HAS, 1, key)]);
            }
        }
    }
}
