//! Exercise the actual typed entry, immediate/object decoders and the
//! compiled Wasm text adapter. A wrong tag must not reach an accessor.
use super::*;
use soroban_env_common::Tag;

#[derive(Default)]
pub(super) struct Inputs {
    numbers: Vec<u128>,
    limbs: Vec<(usize, &'static str)>,
    rows: Vec<(i64, i64)>,
    positions: Vec<(&'static str, usize)>,
}

impl Inputs {
    fn object(&mut self, tag: Tag, bits: u128) -> i64 {
        let index = self.numbers.len() as i64;
        self.numbers.push(bits);
        (index << 33) | tag as i64
    }
}

pub(super) fn imports(linker: &mut Linker<Objects>) {
    for (id, tag, shift) in [
        ("0", Tag::U64Object, 0),
        ("2", Tag::I64Object, 0),
        ("4", Tag::U128Object, 0),
        ("5", Tag::U128Object, 64),
        ("7", Tag::I128Object, 0),
        ("8", Tag::I128Object, 64),
    ] {
        linker
            .func_wrap("i", id, move |mut c: Caller<'_, Objects>, h: i64| {
                assert_eq!(h as u32, tag as u32);
                let index = (h as u64 >> 33) as usize;
                let state = &mut c.data_mut().wide;
                state.limbs.push((index, id));
                (state.numbers[index] >> shift) as i64
            })
            .unwrap();
    }
    for (module, tag) in [("v", Tag::VecObject), ("m", Tag::MapObject)] {
        linker
            .func_wrap(module, "3", move |c: Caller<'_, Objects>, h: i64| {
                assert_eq!(h, tag as i64);
                u32val(c.data().wide.rows.len())
            })
            .unwrap();
    }
    for (module, id, tag) in [
        ("v", "1", Tag::VecObject),
        ("m", "5", Tag::MapObject),
        ("m", "6", Tag::MapObject),
    ] {
        linker
            .func_wrap(
                module,
                id,
                move |mut c: Caller<'_, Objects>, h: i64, pos: i64| {
                    assert_eq!(h, tag as i64);
                    let index = position(pos);
                    let state = &mut c.data_mut().wide;
                    state.positions.push((id, index));
                    let (first, second) = state.rows[index];
                    if id == "6" {
                        second
                    } else {
                        first
                    }
                },
            )
            .unwrap();
    }
}

fn guest(ty: &str, template: &str) -> Renderer {
    let src = format!(
        r#"#![dialect(Rust)]
#![soroban]
extern crate alloc;
use soroban_sdk::*;
#[contract]
pub struct F;
#[contractimpl]
impl F {{
    pub fn run(e: Env, v: {ty}) -> Bytes {{
        let text = alloc::format!("{template}", v);
        Bytes::from_slice(&e, text.as_bytes())
    }}
}}"#
    );
    Renderer::with_program(crate::soroban::build(&src).unwrap())
}

fn output(vm: &mut Renderer, value: i64) -> String {
    let result = vm.run.call(&mut vm.store, value).unwrap();
    std::str::from_utf8(vm.store.data().get(result))
        .unwrap()
        .into()
}

struct Integer {
    name: &'static str,
    small: Tag,
    object: Tag,
    limbs: &'static [&'static str],
    format: fn(u128) -> String,
}

const NUMBERS: &[Integer] = &[
    Integer {
        name: "u64",
        small: Tag::U64Small,
        object: Tag::U64Object,
        limbs: &["0"],
        format: |n| (n as u64).to_string(),
    },
    Integer {
        name: "i64",
        small: Tag::I64Small,
        object: Tag::I64Object,
        limbs: &["2"],
        format: |n| (n as i64).to_string(),
    },
    Integer {
        name: "u128",
        small: Tag::U128Small,
        object: Tag::U128Object,
        limbs: &["5", "4"],
        format: |n| n.to_string(),
    },
    Integer {
        name: "i128",
        small: Tag::I128Small,
        object: Tag::I128Object,
        limbs: &["8", "7"],
        format: |n| (n as i128).to_string(),
    },
];

#[test]
fn wide_scalars_use_one_output_copy_and_one_read_per_object_limb() {
    let mut values = vec![0, u128::MAX, 0xdead_beef_35c0_8888_93ff_83bc_8d8a_7777];
    for n in (0..39)
        .map(|p| 10u128.pow(p))
        .chain((0..128).map(|p| 1u128 << p))
    {
        values.extend([n - 1, n, n + 1, n.wrapping_neg()]);
    }
    for t in NUMBERS {
        for template in ["{}", "{:?}"] {
            let mut vm = guest(t.name, template);
            vm.memory.data_mut(&mut vm.store).fill(0xa5);
            // A malformed public input must fail before any object read.
            assert!(vm.run.call(&mut vm.store, 1).is_err());
            assert!(vm.store.data().wide.limbs.is_empty());
            for &n in &values {
                *vm.store.data_mut() = Objects::default();
                let arg = vm.store.data_mut().wide.object(t.object, n);
                assert_eq!(output(&mut vm, arg), (t.format)(n), "{} {n}", t.name);
                let state = vm.store.data();
                assert_eq!(
                    state.wide.limbs,
                    t.limbs.iter().map(|id| (0, *id)).collect::<Vec<_>>()
                );
                assert_eq!((state.reads, state.writes, state.joins), (0, 1, 0));
            }
            for bits in [0i64, 1, 9, 10, (1 << 55) - 1, 1 << 55, (1 << 56) - 1] {
                *vm.store.data_mut() = Objects::default();
                let arg = (bits << 8) | t.small as i64;
                let number = if t.name.starts_with('i') {
                    (arg >> 8) as u128
                } else {
                    bits as u128
                };
                assert_eq!(output(&mut vm, arg), (t.format)(number));
                assert!(vm.store.data().wide.limbs.is_empty());
            }
            let end = if t.limbs.len() == 1 { 24 } else { 40 };
            assert!(vm.memory.data(&vm.store)[end..].iter().all(|b| *b == 0xa5));
        }
    }
}

#[test]
fn escaped_and_trailing_text_surround_a_wide_display_field() {
    let mut vm = guest("u128", "{{credit}} {} units");
    let amount = vm.store.data_mut().wide.object(Tag::U128Object, u128::MAX);
    assert_eq!(
        output(&mut vm, amount),
        format!("{{credit}} {} units", u128::MAX)
    );
    assert_eq!(vm.store.data().wide.limbs, [(0, "5"), (0, "4")]);
}

#[test]
fn vectors_preserve_sdk_errors_and_continue_after_a_bad_tag() {
    for t in NUMBERS {
        let mut vm = guest(&format!("Vec<{}>", t.name), "{:?}");
        assert_eq!(output(&mut vm, Tag::VecObject as i64), "Vec()");
        let state = &mut vm.store.data_mut().wide;
        let n = if t.name.starts_with('i') {
            1u128 << (t.limbs.len() * 64 - 1)
        } else {
            u128::MAX
        };
        let first = state.object(t.object, n);
        let last = (7 << 8) | t.small as i64;
        state.rows = vec![(first, 0), (1, 0), ((4 << 32) | 3, 0), (last, 0)];
        let error = "Err(Error(Value, UnexpectedType))";
        assert_eq!(
            output(&mut vm, Tag::VecObject as i64),
            format!("Vec(Ok({}), {error}, {error}, Ok(7))", (t.format)(n))
        );
        let state = &vm.store.data().wide;
        assert_eq!(state.positions, [("1", 0), ("1", 1), ("1", 2), ("1", 3)]);
        assert_eq!(state.limbs.len(), t.limbs.len());
    }
}

#[test]
fn maps_normalize_bad_keys_and_values_without_reading_failed_rows_as_objects() {
    let mut vm = guest("Map<u64, i64>", "{:?}");
    assert_eq!(output(&mut vm, Tag::MapObject as i64), "Map()");
    let state = &mut vm.store.data_mut().wide;
    let k = state.object(Tag::U64Object, u64::MAX.into());
    let v = state.object(Tag::I64Object, i64::MIN as u128);
    let unsigned = |n: i64| (n << 8) | Tag::U64Small as i64;
    let signed = |n: i64| (n << 8) | Tag::I64Small as i64;
    state.rows = vec![(0, v), (unsigned(1), 1), (unsigned(2), signed(-7)), (k, v)];
    assert_eq!(
        output(&mut vm, Tag::MapObject as i64),
        format!(
            "Map(Err(ConversionError), Err(ConversionError), Ok((2, -7)), Ok(({}, {})))",
            u64::MAX,
            i64::MIN
        )
    );
    let state = &vm.store.data().wide;
    assert_eq!(
        state.positions,
        [
            ("5", 0),
            ("6", 0),
            ("5", 1),
            ("6", 1),
            ("5", 2),
            ("6", 2),
            ("5", 3),
            ("6", 3)
        ]
    );
    assert_eq!(state.limbs, [(0, "0"), (1, "2")]);
}
