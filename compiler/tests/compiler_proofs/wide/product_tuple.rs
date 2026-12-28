//! Compare all three product projections in one emitted guest. Object
//! reads are immutable. Every successful constructor returns a fresh,
//! well-tagged object word, never the Void sentinel used for None.
use super::*;
use wasmi::{Caller, Engine, Linker, Store};
use wasmparser::{Operator as Op, Parser, Payload};
use z3::ast::Ast;

const THREE: u64 = (3 << 32) | 4;

fn kernel(f: Format) -> Vec<u8> {
    let ty = f.ty;
    compile(
        &format!("a:{ty},b:{ty}"),
        &format!("(Option<{ty}>,{ty},{ty})"),
        "(a.checked_mul(b),a.wrapping_mul(b),a.saturating_mul(b))",
    )
}

// Each relative handle is twice its position in the guest table.
fn handle(index: usize, tag: u32) -> u64 {
    ((index as u64) << 33) | u64::from(tag)
}

// Prove the shared branch for an arbitrary signed 64-bit object times
// two. Addition in 65 bits gives an exact independent specification.
// All access, allocation and publication failures are independent.
fn wrong_double(bytes: &[u8], x: &BV) -> Bool {
    let input = word(handle(0, 65));
    let two = word((2 << 8) | 7);
    let exact = x.sign_ext(1).bvadd(x.sign_ext(1));
    let low = exact.extract(63, 0);
    let over = low.sign_ext(1).ne(&exact);
    let negative = exact.bvslt(BV::from_u64(0, 65));
    let payload = low.extract(55, 0);
    let boxed = payload.sign_ext(8).ne(&low);
    let next = word(handle(1, 65));
    let wrapping = boxed.ite(&next, &payload.concat(BV::from_u64(7, 8)));
    let checked = over.ite(&word(2), &wrapping);
    let clamp = boxed.ite(&word(handle(2, 65)), &next);
    let saturated = over.ite(&clamp, &wrapping);
    let vector = over.ite(
        &boxed.ite(&word(handle(3, 75)), &word(handle(2, 75))),
        &boxed.ite(&word(handle(2, 75)), &word(handle(1, 75))),
    );
    let mut trace = Trace {
        trap: Bool::from_bool(false),
        events: vec![],
        replies: vec![],
    };
    let mut call = |import, guard, args: &[BV], value| {
        let _ = trace.call(import, guard, args);
        trace.replies.last_mut().unwrap().word = value;
    };
    // Both reads occur only for objects. The successful checked object,
    // when present, must be copied to both subsequent vector slots.
    call(
        1,
        Bool::from_bool(true),
        std::slice::from_ref(&input),
        x.clone(),
    );
    call(
        1,
        Bool::from_bool(false),
        std::slice::from_ref(&two),
        word(0),
    );
    for test in [over.not(), over.clone()] {
        call(
            0,
            Bool::and(&[test, boxed.clone()]),
            std::slice::from_ref(&low),
            next.clone(),
        );
    }
    call(
        0,
        Bool::and(&[over.clone(), negative.clone()]),
        &[word(i64::MIN as u64)],
        clamp.clone(),
    );
    call(
        0,
        Bool::and(&[over, negative.not()]),
        &[word(i64::MAX as u64)],
        clamp,
    );
    call(
        2,
        Bool::from_bool(true),
        &[word(4), word(THREE)],
        vector.clone(),
    );
    let module = Module::with_imports(bytes, &[("i", "1", 1), ("i", "2", 1), ("v", "g", 2)]);
    let (actual, events) = module.scripted("run", &[input, two], &trace.replies);
    let publish = events.last().unwrap();
    let incorrect = Bool::or(&[
        publish.word_at(0).ne(checked),
        publish.word_at(8).ne(wrapping),
        publish.word_at(16).ne(saturated),
    ]);
    Bool::or(&[
        trace.counterexample(actual, &events, vector),
        Bool::and(&[publish.enabled.clone(), incorrect]),
    ])
    .simplify()
}

// Change only the clamp direction, leaving overflow detection, wrapping,
// and selection of the cached checked value intact.
fn inverted_clamp(bytes: &[u8]) -> Vec<u8> {
    let mut offsets = vec![];
    for section in Parser::new(0).parse_all(bytes) {
        let Payload::CodeSectionEntry(body) = section.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for triple in ops.windows(3) {
            if let [(Op::I64Xor, _), (Op::I64Const { value: 0 }, _), (Op::I64LtS, at)] = triple {
                offsets.push(*at);
            }
        }
    }
    let [at] = offsets.as_slice() else {
        panic!("missing or ambiguous sign selector")
    };
    let mut changed = bytes.to_vec();
    assert_eq!(changed[*at], 0x53);
    changed[*at] = 0x59; // i64.lt_s -> i64.ge_s
    changed
}

#[derive(Default)]
struct Host {
    objects: Vec<u128>,
    reads: Vec<(i64, usize)>,
    result: Option<[i64; 3]>,
}

impl Host {
    fn fits(f: Format, value: u128) -> bool {
        if f.signed {
            (-(1i128 << 55)..(1i128 << 55)).contains(&(value as i128))
        } else {
            value < (1u128 << 56)
        }
    }

    fn object(&mut self, f: Format, value: u128) -> i64 {
        assert!(
            !Self::fits(f, value),
            "allocated an immediate {}: {value:#x}",
            f.ty
        );
        let raw = handle(self.objects.len(), f.object);
        self.objects.push(value);
        raw as i64
    }

    fn input(&mut self, f: Format, value: u128) -> i64 {
        if Self::fits(f, value) {
            ((value as u64) << 8 | f.small) as i64
        } else {
            self.object(f, value)
        }
    }

    fn read(&self, f: Format, raw: i64) -> u128 {
        if raw as u8 == f.small as u8 {
            if f.signed {
                (raw >> 8) as u128
            } else {
                u128::from(raw as u64 >> 8)
            }
        } else {
            assert_eq!(raw as u32, f.object);
            self.objects[(raw as u64 >> 33) as usize]
        }
    }
}

fn replay(f: Format, bytes: &[u8]) -> impl FnMut(u128, u128) -> [Option<u128>; 3] {
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::new(&engine);
    let parts = f.width as usize / 64;
    for (i, &(namespace, name, _)) in f.imports[..parts].iter().enumerate() {
        linker
            .func_wrap(namespace, name, move |mut c: Caller<'_, Host>, raw: i64| {
                assert_eq!(raw as u32, f.object);
                c.data_mut().reads.push((raw, i));
                (c.data().read(f, raw) >> (64 * i)) as i64
            })
            .unwrap();
    }
    let (namespace, constructor, _) = f.imports[parts];
    if parts == 1 {
        linker
            .func_wrap(
                namespace,
                constructor,
                move |mut c: Caller<'_, Host>, n: i64| {
                    let value = if f.signed {
                        n as u128
                    } else {
                        u128::from(n as u64)
                    };
                    c.data_mut().object(f, value)
                },
            )
            .unwrap();
    } else {
        linker
            .func_wrap(
                namespace,
                constructor,
                move |mut c: Caller<'_, Host>, hi: i64, lo: i64| {
                    c.data_mut()
                        .object(f, (hi as u128) << 64 | u128::from(lo as u64))
                },
            )
            .unwrap();
    }
    linker
        .func_wrap("v", "g", |mut c: Caller<'_, Host>, start: i64, n: i64| {
            assert_eq!((start, n as u64), (4, THREE));
            let mut data = [0; 24];
            c.get_export("memory")
                .unwrap()
                .into_memory()
                .unwrap()
                .read(&c, 0, &mut data)
                .unwrap();
            let fields = std::array::from_fn(|i| {
                i64::from_le_bytes(data[8 * i..8 * i + 8].try_into().unwrap())
            });
            assert!(c.data_mut().result.replace(fields).is_none());
            handle(c.data().objects.len(), 75) as i64
        })
        .unwrap();
    let mut store = Store::new(&engine, Host::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, "run")
        .unwrap();
    // Reject Void and a malformed object minor before any limb access.
    for bad in [2, i64::from(f.object) | 256] {
        let small = f.small as i64;
        for invalid in [(bad, small), (small, bad)] {
            let trap = run.call(&mut store, invalid).unwrap_err();
            assert_eq!(
                trap.as_trap_code(),
                Some(wasmi::TrapCode::UnreachableCodeReached)
            );
            assert!(
                store.data().reads.is_empty()
                    && store.data().objects.is_empty()
                    && store.data().result.is_none()
            );
        }
    }
    move |a, b| {
        *store.data_mut() = Host::default();
        let inputs = [a, b].map(|n| store.data_mut().input(f, n));
        let initial = store.data().objects.len();
        let returned = run.call(&mut store, (inputs[0], inputs[1])).unwrap();
        let host = store.data();
        assert_eq!(returned as u64, handle(host.objects.len(), 75));
        let expected = inputs
            .into_iter()
            .filter(|&h| h as u32 == f.object)
            .flat_map(|h| (0..parts).map(move |part| (h, part)))
            .collect::<Vec<_>>();
        assert_eq!(host.reads, expected);
        let words = host.result.unwrap();
        if words[0] != 2 {
            assert_eq!(words, [words[0]; 3]);
        }
        let mut allocated = initial;
        for &raw in if words[0] == 2 {
            &words[1..]
        } else {
            &words[..1]
        } {
            assert_ne!(raw, 2);
            if raw as u32 == f.object {
                assert_eq!(raw as u64, handle(allocated, f.object));
                allocated += 1;
            }
        }
        assert_eq!(allocated, host.objects.len());
        words.map(|raw| (raw != 2).then(|| host.read(f, raw)))
    }
}

#[test]
fn doubled_i64_products_preserve_every_output_slot_and_host_failure() {
    let f = FORMATS[1];
    let bytes = kernel(f);
    let x = BV::new_const("multiplicand", 64);
    unsat("shared signed double", wrong_double(&bytes, &x));
    let damaged = inverted_clamp(&bytes);
    // A positive overflow with a small wrapped value still needs MAX.
    let wrong = wrong_double(&damaged, &x);
    let solver = solver_for(Bool::and(&[x.eq(word(i64::MAX as u64)), wrong]));
    assert_eq!(solver.check(), SatResult::Sat);
    let input = i64::MAX as u128;
    let result = [None, Some((-2i64) as u128), Some(input)];
    assert_eq!(replay(f, &bytes)(input, 2), result);
    assert_eq!(
        replay(f, &damaged)(input, 2),
        [None, result[1], Some(i64::MIN as u128)]
    );
}

#[test]
fn the_full_width_minimum_times_minus_one_saturates_up_not_down() {
    // Both signs are negative. The wrapped product has its sign bit
    // set, so using the result's sign would choose the opposite limit.
    let f = FORMATS[3];
    let bytes = kernel(f);
    let (min, minus_one) = (i128::MIN as u128, (-1i128) as u128);
    assert_eq!(
        replay(f, &bytes)(min, minus_one),
        [None, Some(min), Some(i128::MAX as u128)]
    );
    assert_eq!(
        replay(f, &inverted_clamp(&bytes))(min, minus_one),
        [None, Some(min), Some(min)]
    );
}

#[test]
fn wide_product_tuples_match_rust_at_sign_object_and_limb_boundaries() {
    macro_rules! compare {
        ($f:expr,$ty:ty) => {{
            let f = $f;
            let bytes = kernel(f);
            let mut run = replay(f, &bytes);
            let mut edges = vec![<$ty>::MIN, <$ty>::MAX, 0, 1, 2, 3];
            let one: $ty = 1;
            let two: $ty = 2;
            for bit in [31, 32, 55, 56, 63, 64, 95, 96, 127] {
                if bit < f.width {
                    let power = (1u128 << bit) as $ty;
                    edges.extend([
                        power.wrapping_sub(1),
                        power,
                        power.wrapping_add(1),
                        power.wrapping_neg(),
                    ]);
                }
            }
            edges.extend([one.wrapping_neg(), two.wrapping_neg()]);
            edges.sort_unstable();
            edges.dedup();
            for &a in &edges {
                for &b in &edges {
                    let rust = [
                        a.checked_mul(b).map(|value| value as u128),
                        Some(a.wrapping_mul(b) as u128),
                        Some(a.saturating_mul(b) as u128),
                    ];
                    assert_eq!(run(a as u128, b as u128), rust, "{}: {a} * {b}", f.ty);
                }
            }
        }};
    }
    compare!(FORMATS[0], u64);
    compare!(FORMATS[1], i64);
    compare!(FORMATS[2], u128);
    compare!(FORMATS[3], i128);
}
