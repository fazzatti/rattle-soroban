use super::*;
use adapters::u32val;
use wasmi::{Engine, Linker, Module, Store, Val};

struct Case {
    pool: Pool,
    layout: Layout,
    bodies: Vec<Adapter>,
    space: linear::Space,
}

impl Case {
    fn new(n: i128) -> Self {
        let mut pool = Pool {
            wide_reads: true,
            numeric_reads: true,
            ..Default::default()
        };
        let mut layout = Layout::default();
        layout.globals.extend([17, 29, 0]);
        let call = Call {
            op: Op::Literal(n.to_string()),
            args: vec![],
            ret: Ty::I128,
        };
        layout.intern(Helper::Typed(call.clone()));
        layout.intern(Helper::Typed(call.clone()));
        layout.intern(Helper::Word(Ty::I128, 0));
        layout.intern(Helper::Word(Ty::I128, 1));
        let defs = Defs::default();
        let mut body = Body::new(&mut pool, &mut layout, &defs, 0);
        body.adapter(&call);
        let mut bodies = vec![body.finish(0)];
        for i in 0..2 {
            let mut body = Body::new(&mut pool, &mut layout, &defs, 1);
            body.unpack_word(&Ty::I128, i);
            bodies.push(body.finish(1));
        }
        assert_eq!(layout.helpers[3].argc(), 3);
        bodies.push(Adapter::default());
        Self {
            pool,
            layout,
            bodies,
            space: linear::Space::default(),
        }
    }

    fn install(&mut self) {
        install(
            &self.pool,
            &mut self.layout,
            &mut self.bodies,
            std::slice::from_ref(&self.space),
        );
    }
}

#[test]
fn signed_limbs_remain_exact_and_fallback_calls_keep_their_relocation() {
    for n in [i128::MIN, -(1i128 << 55) - 1, 1i128 << 55, i128::MAX] {
        let mut c = Case::new(n);
        c.install();
        assert_eq!(c.layout.globals, [17, 29, 0, 0]);
        assert!(matches!(
            c.bodies[0].ops.as_slice(),
            [.., I::Call(0), I::GlobalSet(3), I::End, I::GlobalGet(3)]
        ));
        c.layout.bindings = vec![Binding::Call(51); 4];
        for (id, expected) in [(1, n as i64), (2, (n >> 64) as i64)] {
            let body = &c.bodies[id];
            assert_eq!(body.checks, [(26, 3)]);
            let ops = body.resolved(&c.layout, 0);
            assert!(matches!(&ops[17..], [G(0), I::GlobalGet(3), I::I64Eq,
                I::If(Block::Result(I64)), K(value), I::Else,
                G(0), K(_), K(_), I::Call(51), I::End, I::End] if *value == expected));
        }
    }
    for n in [-(1i128 << 55), (1i128 << 55) - 1] {
        let mut c = Case::new(n);
        c.install();
        assert_eq!(c.layout.globals.len(), 3);
        // Even a matching pair of explicit limbs cannot promote an immediate.
        c.pool.hosts.push("obj_from_i128_pieces");
        c.bodies[0].ops = vec![K((n >> 64) as i64), K(n as i64), I::Call(0)];
        c.install();
        assert_eq!(c.layout.globals.len(), 3);
    }
}

#[test]
fn unknown_shapes_observers_and_single_use_sites_do_not_acquire_a_global() {
    let reject = |edit: fn(&mut Case)| {
        let mut c = Case::new(i128::MAX);
        edit(&mut c);
        let before = c.layout.globals.clone();
        c.install();
        assert_eq!(c.layout.globals, before);
    };
    reject(|c| c.pool.wide_reads = false);
    reject(|c| c.pool.numeric_reads = false);
    reject(|c| c.pool.shared_codec = true);
    reject(|c| c.layout.globals.resize(128, 0));
    reject(|c| c.space.observes_handles = true);
    reject(|c| c.layout.uses[0] = 1);
    reject(|c| c.layout.helpers[3] = Helper::Page);
    reject(|c| {
        c.layout.helpers[0] = Helper::Typed(Call {
            op: Op::ExplicitHost("bytes_copy_to_linear_memory".into()),
            args: vec![],
            ret: Ty::Void,
        })
    });
    reject(|c| c.bodies.truncate(3));
    reject(|c| c.bodies[0].checks.push((2, 0)));
    reject(|c| c.bodies[0].dynamic.push(0));
    reject(|c| c.bodies[0].ops[0] = K(-1));
    reject(|c| c.bodies[0].ops[1] = K(0));
    reject(|c| c.pool.hosts[0] = "obj_from_u128_pieces");
    reject(|c| c.bodies[1].ops[12] = P(68));
    reject(|c| c.bodies[2].ops[18] = K(u32val(8)));
    reject(|c| c.bodies[1].ops[19] = K(0));
    reject(|c| c.bodies[2].ops[20] = I::Call(2));
    reject(|c| c.bodies[2].checks.clear());
    reject(|c| c.bodies[1].checks[0].0 -= 1);
    reject(|c| c.bodies[2].dynamic.push(0));
}

#[derive(Default)]
struct Trace {
    objects: Vec<i128>,
    reads: Vec<i128>,
    builds: usize,
    balances: usize,
    fail_once: bool,
}

impl Trace {
    fn object(&mut self, n: i128) -> i64 {
        let id = self.objects.len() as i64;
        self.objects.push(n);
        (id << 33) | 69
    }

    fn value(&self, word: i64) -> i128 {
        if word & 255 == 11 {
            return (word >> 8) as i128;
        }
        assert_eq!(word as u32, 69);
        self.objects[(word as u64 >> 33) as usize]
    }
}

fn link(engine: &Engine, module: &Module) -> Linker<Trace> {
    let mut linker = Linker::<Trace>::new(engine);
    for import in module.imports() {
        let name = host::IMPORTS
            .iter()
            .find(|h| (h.1, h.2) == (import.module(), import.name()))
            .unwrap()
            .0;
        linker
            .func_new(
                import.module(),
                import.name(),
                import.ty().func().unwrap().clone(),
                move |mut c, args, out| {
                    let raw = |i: usize| args[i].i64().unwrap();
                    let symbol = |s: &str| {
                        soroban_env_common::Symbol::try_from_small_str(s)
                            .unwrap()
                            .to_val()
                            .get_payload() as i64
                    };
                    let result = match name {
                        "has_contract_data" => 1,
                        "get_contract_data" => match raw(0) {
                            k if k == symbol("Supply") => 11,
                            k if k == symbol("Virtual") => 267,
                            k if k == symbol("Asset") => 77,
                            _ => panic!("unexpected storage key"),
                        },
                        "obj_from_i128_pieces" => {
                            let n = (i128::from(raw(0)) << 64) | i128::from(raw(1) as u64);
                            if n == i128::MAX {
                                if std::mem::take(&mut c.data_mut().fail_once) {
                                    return Err(wasmi::Error::new("constructor failed"));
                                }
                                c.data_mut().builds += 1;
                            }
                            c.data_mut().object(n)
                        }
                        "obj_cmp" => c.data().value(raw(0)).cmp(&c.data().value(raw(1))) as i64,
                        "serialize_to_bytes" => {
                            let n = c.data().value(raw(0));
                            c.data_mut().reads.push(n);
                            72
                        }
                        "bytes_copy_to_linear_memory" => {
                            assert_eq!((raw(0), raw(1), raw(3)), (72, u32val(4), u32val(16)));
                            let bytes = c.data().reads.last().unwrap().to_be_bytes();
                            let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                            memory
                                .write(&mut c, (raw(2) as u64 >> 32) as usize, &bytes)
                                .unwrap();
                            2
                        }
                        "get_current_contract_address" => (2_i64 << 32) | 77,
                        "vec_new" | "vec_new_from_linear_memory" | "vec_push_back" => 75,
                        "call" => {
                            assert_eq!(raw(1), symbol("balance"));
                            c.data_mut().balances += 1;
                            // A distinct handle carrying the same value as the
                            // literal. The vault must still compare by value.
                            c.data_mut().object(i128::MAX)
                        }
                        _ => panic!("unexpected call {name}"),
                    };
                    out[0] = Val::I64(result);
                    Ok(())
                },
            )
            .unwrap();
    }
    linker
}

#[test]
fn vault_limits_share_one_successful_construction_per_frame_and_skip_its_xdr() {
    use wasmparser::{Operator, Parser, Payload};
    for goal in [
        crate::OptimizationGoal::Cpu,
        crate::OptimizationGoal::Memory,
    ] {
        let mut p =
            crate::soroban::build(include_str!("../../../examples/vault/vault.rt")).unwrap();
        frontend::constants::simplify(&mut p);
        forward_rows(&mut p);
        p.defs.optimization = goal;
        let (mut bytes, layout) = encode(&p).unwrap();
        lift::decode(&mut p, &bytes).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &bytes[..]).unwrap();
        let linker = link(&engine, &module);
        for method in ["max_mint", "max_deposit"] {
            let mut store = Store::new(
                &engine,
                Trace {
                    fail_once: true,
                    ..Default::default()
                },
            );
            let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
            let limit = instance.get_typed_func::<i64, i64>(&store, method).unwrap();
            let err = limit.call(&mut store, 77).unwrap_err();
            assert!(err.to_string().contains("constructor failed"));
            assert_eq!(limit.call(&mut store, 77).unwrap(), 11);
            assert_eq!(store.data().balances, 1);
            assert_eq!(store.data().builds, 1);
            assert!(!store.data().reads.contains(&i128::MAX));
            assert!(store.data().reads.contains(&(i128::MAX - 1)));
        }
        // Replay binds each exact handle comparison, not just the
        // constructor import and result type.
        let slot = layout.mutable_globals as u32 - 1;
        let mut guards = Vec::new();
        for item in Parser::new(0).parse_all(&bytes) {
            let Payload::CodeSectionEntry(body) = item.unwrap() else {
                continue;
            };
            let mut previous = false;
            for step in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (op, at) = step.unwrap();
                if previous && matches!(op, Operator::I64Eq) {
                    guards.push(at);
                }
                previous =
                    matches!(op, Operator::GlobalGet { global_index } if global_index == slot);
            }
        }
        assert!(guards.len() >= 2);
        bytes[guards[0]] = 0x52; // i64.ne
        assert!(lift::decode(&mut p, &bytes).is_err());
    }
}
