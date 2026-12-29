//! Compare emitted renderers against the pinned guest formatting implementations.
use super::*;
use soroban_env_common::Val;
use wasmi::{Caller, Engine, Linker, Module, Store, TypedFunc};

#[path = "format_wide.rs"]
mod wide;

#[derive(Default)]
struct Objects {
    bytes: Vec<Vec<u8>>,
    copied: usize,
    reads: usize,
    writes: usize,
    joins: usize,
    wide: wide::Inputs,
}

impl Objects {
    fn add(&mut self, bytes: Vec<u8>) -> i64 {
        let handle = (self.bytes.len() as i64) << 32 | 72;
        self.bytes.push(bytes);
        handle
    }

    fn get(&self, handle: i64) -> &[u8] {
        assert_eq!(handle as u32, 72);
        &self.bytes[(handle as u64 >> 32) as usize]
    }
}

fn position(word: i64) -> usize {
    assert_eq!(word as u32, 4);
    (word as u64 >> 32) as usize
}

struct Renderer {
    store: Store<Objects>,
    run: TypedFunc<i64, i64>,
    memory: wasmi::Memory,
}

impl Renderer {
    fn new(how: Render) -> Self {
        // Use the normal serializer and canonical helper replay, passing
        // raw words directly so even noncanonical Val cases are observable.
        let mut program = crate::soroban::build(
            "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn run(v:Val)->Val{v}",
        )
        .unwrap();
        program.methods[0].code = vec![
            Step::Get(0),
            Step::Call(Call {
                op: Op::Render(how),
                args: vec![Ty::Val],
                ret: Ty::OwnedText,
            }),
        ];
        Self::with_program(program)
    }

    fn with_program(mut program: Program) -> Self {
        let wasm = emit(&program).unwrap();
        decode(&mut program, &wasm).unwrap();
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        wide::imports(&mut linker);
        linker
            .func_wrap("b", "8", |c: Caller<'_, Objects>, h: i64| {
                u32val(c.data().get(h).len())
            })
            .unwrap();
        linker
            .func_wrap(
                "b",
                "1",
                |mut c: Caller<'_, Objects>, h: i64, from: i64, ptr: i64, size: i64| {
                    let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                    let n = position(size);
                    let offset = position(from);
                    assert_eq!(offset, c.data().copied);
                    let bytes = c.data().get(h)[offset..offset + n].to_vec();
                    memory.write(&mut c, position(ptr), &bytes).unwrap();
                    c.data_mut().copied += n;
                    c.data_mut().reads += 1;
                    2i64
                },
            )
            .unwrap();
        linker
            .func_wrap(
                "b",
                "3",
                |mut c: Caller<'_, Objects>, ptr: i64, size: i64| {
                    let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                    let mut output = vec![0; position(size)];
                    memory.read(&c, position(ptr), &mut output).unwrap();
                    c.data_mut().writes += 1;
                    c.data_mut().add(output)
                },
            )
            .unwrap();
        linker
            .func_wrap("b", "e", |mut c: Caller<'_, Objects>, a: i64, b: i64| {
                let bytes = [c.data().get(a), c.data().get(b)].concat();
                c.data_mut().joins += 1;
                c.data_mut().add(bytes)
            })
            .unwrap();
        let mut store = Store::new(&engine, Objects::default());
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let run = instance.get_typed_func(&store, "run").unwrap();
        let memory = instance.get_memory(&store, "memory").unwrap();
        Self { store, run, memory }
    }

    fn scalar(&mut self, raw: u64, expected: String) {
        *self.store.data_mut() = Objects::default();
        let result = self.run.call(&mut self.store, raw as i64).unwrap();
        let host = self.store.data();
        assert_eq!((host.reads, host.writes, host.joins), (0, 1, 0));
        assert_eq!(
            std::str::from_utf8(host.get(result)).unwrap(),
            expected,
            "raw {raw:#018x}"
        );
    }

    fn debug(&mut self, raw: u64) {
        self.scalar(raw, format!("{:?}", Val::from_payload(raw)));
    }
}

#[test]
fn all_wire_tags_render_like_guest_vals_even_with_malformed_payloads() {
    let mut vm = Renderer::new(Render::Val);
    for tag in 0..=255 {
        for body in [
            0,
            1,
            1 << 55,
            (1 << 55) - 1,
            0x0012_3456_7890_abcd,
            (1 << 56) - 1,
        ] {
            vm.debug(body << 8 | tag);
        }
    }
    // Zero digits in the middle, high bits outside the nine-digit field,
    // and the entire symbol alphabet in both leading and trailing positions.
    for digit in 0..64 {
        vm.debug((3 << 62) | (digit << 56) | (digit << 8) | 14);
    }
    for kind in (0..=10).chain([0xff_ffff]) {
        for code in (0..=10).chain([1 << 31, 0xffff_ffff]) {
            vm.debug((code << 32) | (kind << 8) | 3);
        }
    }
}

#[test]
fn decimal_formatting_distinguishes_signed_and_unsigned_extremes() {
    let mut signed = Renderer::new(Render::Decimal { signed: true });
    let mut unsigned = Renderer::new(Render::Decimal { signed: false });
    for n in [0, 1, 9, 10, 100, 1 << 31, i32::MAX as u32, u32::MAX] {
        signed.scalar(
            Val::from_i32(n as i32).to_val().get_payload(),
            (n as i32).to_string(),
        );
        unsigned.scalar(Val::from_u32(n).to_val().get_payload(), n.to_string());
    }
}

#[test]
fn byte_lists_match_rust_across_partial_blocks_and_carry_boundaries() {
    for array in [false, true] {
        let mut vm = Renderer::new(Render::Bytes { array });
        // This isolated renderer has its digit pairs at the start of
        // memory. Poison the rest, including previously unused slots.
        let data = vm.memory.data_mut(&mut vm.store);
        let digits = data[..200].to_vec();
        data[200..].fill(0xa5);
        for n in [
            0usize, 1, 255, 256, 257, 512, 513, 769, 1024, 1793, 4097, 8201, 0,
        ] {
            let input = if n == 512 {
                vec![u8::MAX; n] // two maximum-width blocks, including the final ']'
            } else {
                (0..n).map(|i| (i ^ (i >> 8)) as u8).collect()
            };
            let expected = format!("{input:?}");
            let expected = if array {
                &expected
            } else {
                &expected[1..expected.len() - 1]
            };
            *vm.store.data_mut() = Objects::default();
            let handle = vm.store.data_mut().add(input);
            let result = vm.run.call(&mut vm.store, handle).unwrap();
            let host = vm.store.data();
            assert_eq!(
                std::str::from_utf8(host.get(result)).unwrap(),
                expected,
                "n={n}"
            );
            assert_eq!(host.copied, n);
            assert_eq!(host.reads, n.div_ceil(256));
            assert_eq!(host.writes, host.reads.max(1));
            assert_eq!(host.joins + 1, host.writes);
            let data = vm.memory.data(&vm.store);
            assert_eq!(data[..200], digits);
            // The shared scratch range contains one block, alignment
            // padding for punctuation and 24 handle slots for carries.
            assert!(data[200 + 5 * 256 + 8 + 24 * 8..]
                .iter()
                .all(|b| *b == 0xa5));
        }
    }
}
