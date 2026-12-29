//! Replay against a full-width product independent of the guest's limb plan.
//! The in-process host supplies only limb access, construction and vec_new.
use super::*;
use wasmi::{Caller, Engine, Linker, Store};
use wasmparser::{Operator as Op, Parser, Payload};

struct Host {
    format: Format,
    objects: Vec<u128>,
    result: Option<[u128; 2]>,
}

impl Host {
    fn object(&mut self, value: u128) -> i64 {
        let handle = self.objects.len() as u64;
        self.objects.push(value);
        ((handle << 33) | u64::from(self.format.object)) as i64
    }

    fn input(&mut self, value: u128) -> i64 {
        if value < 1u128 << 56 {
            (((value as u64) << 8) | self.format.small) as i64
        } else {
            self.object(value)
        }
    }

    fn read(&self, word: i64) -> u128 {
        if word as u8 == self.format.small as u8 {
            u128::from(word as u64 >> 8)
        } else {
            assert_eq!(word as u32, self.format.object);
            self.objects[(word as u64 >> 33) as usize]
        }
    }
}

fn runner(f: Format, bytes: &[u8], extra: bool) -> impl FnMut([u128; 4]) -> [u128; 2] {
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::new(&engine);
    for (i, &(namespace, name, _)) in f.imports[..f.imports.len() - 1].iter().enumerate() {
        linker
            .func_wrap(namespace, name, move |c: Caller<'_, Host>, h: i64| {
                assert_eq!(h as u32, f.object);
                (c.data().read(h) >> (64 * i)) as i64
            })
            .unwrap();
    }
    let &(namespace, constructor, _) = f.imports.last().unwrap();
    if f.width == 128 {
        linker
            .func_wrap(
                namespace,
                constructor,
                |mut c: Caller<'_, Host>, high: i64, low: i64| {
                    c.data_mut()
                        .object((high as u128) << 64 | u128::from(low as u64))
                },
            )
            .unwrap();
    } else {
        linker
            .func_wrap(
                namespace,
                constructor,
                |mut c: Caller<'_, Host>, value: i64| c.data_mut().object(u128::from(value as u64)),
            )
            .unwrap();
    }
    linker
        .func_wrap(
            "v",
            "g",
            |mut c: Caller<'_, Host>, start: i64, count: i64| {
                assert_eq!((start, count as u64), (4, COUNT));
                let mut data = [0; 16];
                c.get_export("memory")
                    .unwrap()
                    .into_memory()
                    .unwrap()
                    .read(&c, 0, &mut data)
                    .unwrap();
                let words = std::array::from_fn(|i| {
                    c.data().read(i64::from_le_bytes(
                        data[8 * i..8 * i + 8].try_into().unwrap(),
                    ))
                });
                assert!(c.data_mut().result.replace(words).is_none());
                75i64
            },
        )
        .unwrap();
    let mut store = Store::new(
        &engine,
        Host {
            format: f,
            objects: vec![],
            result: None,
        },
    );
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    move |values: [u128; 4]| {
        store.data_mut().objects.clear();
        let [a, b, c, d] = values.map(|v| store.data_mut().input(v));
        let result = if extra {
            instance
                .get_typed_func::<(i64, i64, i64, i64), i64>(&store, "run")
                .unwrap()
                .call(&mut store, (a, b, c, d))
        } else {
            instance
                .get_typed_func::<(i64, i64, i64), i64>(&store, "run")
                .unwrap()
                .call(&mut store, (a, b, c))
        };
        assert_eq!(result.unwrap(), 75);
        store.data_mut().result.take().unwrap()
    }
}

fn reference(width: u32, [a, b, c, d]: [u128; 4], extra: bool) -> [u128; 2] {
    use ethnum::U256;

    // Even MAX * MAX + 2 * MAX fits exactly in twice the input width.
    // The SDK integer suite also runs the Rust 1.96 carry methods directly.
    let mask = u128::MAX >> (128 - width);
    assert!([a, b, c, d].iter().all(|&word| word <= mask));
    let product =
        U256::from(a) * U256::from(b) + U256::from(c) + U256::from(if extra { d } else { 0 });
    [product.as_u128() & mask, (product >> width).as_u128()]
}

#[test]
fn rust_and_real_wasm_agree_at_each_limb_and_object_boundary() {
    for f in [FORMATS[0], FORMATS[2]] {
        let max = u128::MAX >> (128 - f.width);
        let mut edges = vec![0, 1, 2, max - 1, max];
        for bit in [31, 32, 55, 56, 63, 64, 95, 96, 127] {
            if bit < f.width {
                edges.extend([(1u128 << bit) - 1, 1u128 << bit]);
            }
        }
        for extra in [false, true] {
            for split in [false, true] {
                let bytes = kernel(f.ty, f.ty, extra, split);
                let mut run = runner(f, &bytes, extra);
                for &a in &edges {
                    for &b in &edges {
                        for v in [[a, b, 0, 0], [a, b, max, max], [a, b, max - b, a]] {
                            assert_eq!(run(v), reference(f.width, v, extra), "{} {v:?}", f.ty);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn wrong_carry_shifts_and_comparisons_are_detected_and_replayed() {
    for f in [FORMATS[0], FORMATS[2]] {
        let bytes = kernel(f.ty, f.ty, true, false);
        let mut shifts = vec![];
        let mut comparisons = vec![];
        for payload in Parser::new(0).parse_all(&bytes) {
            let Payload::CodeSectionEntry(body) = payload.unwrap() else {
                continue;
            };
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            let Some(first) = ops.iter().position(|(op, _)| matches!(op, Op::I64Mul)) else {
                continue;
            };
            if let Some(offset) = ops[first..].windows(2).find_map(|w| {
                matches!(
                    (&w[0].0, &w[1].0),
                    (Op::I64Const { value: 32 }, Op::I64ShrU)
                )
                .then_some(w[0].1)
            }) {
                shifts.push(offset);
            }
            if let Some((_, at)) = ops[first..].iter().find(|(op, _)| matches!(op, Op::I64LtU)) {
                comparisons.push(*at);
            }
        }
        assert_eq!(shifts.len(), 1);
        assert_eq!(comparisons.len(), 1);
        for shift in [true, false] {
            let mut changed = bytes.clone();
            let (prefix, y) = if shift {
                let at = shifts[0];
                assert_eq!(&changed[at..at + 2], &[0x42, 32]);
                changed[at + 1] = 31;
                (1u64 << 32, u64::from(u32::MAX))
            } else {
                let at = comparisons[0];
                assert_eq!(changed[at], 0x54);
                changed[at] = 0x58; // lt_u -> le_u
                (0, 2)
            };
            // Search only immediate input words for the SAT controls.
            // High-limb mismatches may still cause an output allocation.
            let raw = BV::new_const("carry_factor", 32);
            let first = raw
                .zero_ext(32)
                .bvor(word(prefix))
                .bvshl(word(8))
                .bvor(word(f.small));
            let args = [
                first,
                word((y << 8) | f.small),
                word(f.small),
                word(f.small),
            ];
            let solver = solver_for(wide(&changed, f, &args, false));
            assert_eq!(solver.check(), SatResult::Sat);
            let factor = solver
                .get_model()
                .unwrap()
                .eval(&raw, true)
                .unwrap()
                .as_u64()
                .unwrap();
            let v = [u128::from(prefix | factor), u128::from(y), 0, 0];
            let right = reference(f.width, v, true);
            assert_eq!(runner(f, &bytes, true)(v), right);
            assert_ne!(runner(f, &changed, true)(v), right);
        }
    }
}
