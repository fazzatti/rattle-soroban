//! Run the original guest end-to-end against a minimal object table.
//! Only input and output limb access and comparisons use the mock host.
use super::*;
use wasmi::{Caller, Engine, Linker, Store};

#[derive(Debug, PartialEq, Eq)]
pub(in super::super) enum Answer {
    Trap,
    Absent,
    Value(u128),
}

struct Host {
    fmt: Format,
    objects: Vec<u128>,
}

impl Host {
    fn object(&mut self, value: u128) -> i64 {
        let index = self.objects.len() as u64;
        self.objects.push(value);
        ((index << 33) | u64::from(self.fmt.object)) as i64
    }

    fn input(&mut self, value: u128) -> i64 {
        let inline = ((value as u64) << 8) | self.fmt.small;
        if self.read(inline as i64) == value {
            inline as i64
        } else {
            self.object(value)
        }
    }

    fn read(&self, raw: i64) -> u128 {
        if raw as u8 == self.fmt.small as u8 {
            if self.fmt.signed {
                (raw >> 8) as u128
            } else {
                (raw as u64 >> 8) as u128
            }
        } else {
            assert_eq!(raw as u32, self.fmt.object);
            self.objects[(raw as u64 >> 33) as usize]
        }
    }
}

pub(in super::super) fn guest(f: Format, bytes: &[u8]) -> impl FnMut(u128, u128) -> Answer {
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::new(&engine);
    let limbs = (f.width / 64) as usize;
    for (i, &(module, name, _)) in f.imports[..limbs].iter().enumerate() {
        linker
            .func_wrap(module, name, move |c: Caller<'_, Host>, handle: i64| {
                assert_eq!(handle as u32, f.object);
                (c.data().read(handle) >> (i * 64)) as i64
            })
            .unwrap();
    }
    // A native single-word square root always fits the small tag.
    if limbs == 2 {
        let (module_name, constructor, _) = f.imports[2];
        linker
            .func_wrap(
                module_name,
                constructor,
                |mut c: Caller<'_, Host>, high: i64, low: i64| {
                    c.data_mut()
                        .object((high as u128) << 64 | u128::from(low as u64))
                },
            )
            .unwrap();
    }
    // Wrapping and Euclidean methods can compare signed primitive values
    // outside the kernel, notably when testing MIN and negative divisors.
    linker
        .func_wrap("x", "0", |c: Caller<'_, Host>, x: i64, y: i64| {
            let a = c.data().read(x);
            let b = c.data().read(y);
            if c.data().fmt.signed {
                (a as i128).cmp(&(b as i128)) as i64
            } else {
                a.cmp(&b) as i64
            }
        })
        .unwrap();
    let mut store = Store::new(
        &engine,
        Host {
            fmt: f,
            objects: vec![],
        },
    );
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, "run")
        .unwrap();
    move |x, y| {
        let objects = store.data_mut();
        objects.objects.clear();
        let args = (objects.input(x), objects.input(y));
        match run.call(&mut store, args) {
            Err(error) => {
                assert_eq!(
                    error.as_trap_code(),
                    Some(wasmi::TrapCode::UnreachableCodeReached)
                );
                Answer::Trap
            }
            Ok(2) => Answer::Absent,
            Ok(raw) => Answer::Value(store.data().read(raw)),
        }
    }
}

fn reference(f: Format, op: &str, a: u128, b: u128) -> Answer {
    let result = if b == 0 {
        None
    } else if f.signed {
        let (x, y) = (a as i128, b as i128);
        let signed = match op {
            "x / y" | "x.checked_div(y)" => x.checked_div(y),
            "x % y" | "x.checked_rem(y)" => x.checked_rem(y),
            "x.rem_euclid(y)" | "x.checked_rem_euclid(y)" => x.checked_rem_euclid(y),
            "x.div_euclid(y)" | "x.checked_div_euclid(y)" => x.checked_div_euclid(y),
            "x.wrapping_div(y)" => Some(x.wrapping_div(y)),
            "x.wrapping_rem(y)" => Some(x.wrapping_rem(y)),
            "x.wrapping_div_euclid(y)" => Some(x.wrapping_div_euclid(y)),
            "x.wrapping_rem_euclid(y)" => Some(x.wrapping_rem_euclid(y)),
            "x.saturating_div(y)" => Some(x.saturating_div(y)),
            _ => panic!("unknown operation {op}"),
        };
        signed.map(|n| n as u128)
    } else {
        match op {
            "x / y" | "x.checked_div(y)" => a.checked_div(b),
            "x % y" | "x.checked_rem(y)" | "x.rem_euclid(y)" | "x.checked_rem_euclid(y)" => {
                a.checked_rem(b)
            }
            _ => panic!("unknown operation {op}"),
        }
    };
    match result {
        Some(n) => Answer::Value(n),
        None if op.contains("checked") => Answer::Absent,
        None => Answer::Trap,
    }
}

#[test]
fn signed_minimum_zero_divisors_and_limb_crossings_match_rust_in_wasmi() {
    let edges = [
        0,
        1,
        2,
        3,
        7,
        (1 << 55) - 1,
        1 << 55,
        (1 << 56) - 1,
        1 << 56,
        (1 << 64) - 1,
        1 << 64,
        (1 << 64) + 1,
        1 << 91,
        (1 << 127) - 1,
        1 << 127,
        (1 << 127) + 1,
        0x88776655_44332211_fedcba98_76543210,
        (-7i128) as u128,
        (-3i128) as u128,
        (-2i128) as u128,
        u128::MAX,
    ];
    let extra = [
        "x.div_euclid(y)",
        "x.checked_div_euclid(y)",
        "x.wrapping_div(y)",
        "x.wrapping_rem(y)",
        "x.wrapping_div_euclid(y)",
        "x.wrapping_rem_euclid(y)",
        "x.saturating_div(y)",
    ];
    for f in [FORMATS[2], FORMATS[3]] {
        for op in OPS
            .into_iter()
            .chain(extra.into_iter().filter(|_| f.signed))
        {
            let bytes = f.bytes(op);
            let mut run = guest(f, &bytes);
            for a in edges {
                for b in edges {
                    assert_eq!(
                        run(a, b),
                        reference(f, op, a, b),
                        "{} {op} on {a:#x}, {b:#x}",
                        f.ty
                    );
                }
            }
        }
    }
}

#[test]
fn native_digit_transitions_and_the_full_width_cutoff_match_rust() {
    let cases = [
        // First digit takes 63 bits and leaves zero. The remaining
        // one bit, not clz(0) = 64, determines the final shift.
        ((1u128 << 64) + 2, 3u128),
        ((1 << 64) + 3, 3),
        // A nonzero high quotient followed by that same transition.
        ((10 << 64) + 3, 3),
        // Digit widths of 32 and 1 at the first step.
        ((1 << 95) | u128::from(u64::MAX), (1 << 32) - 1),
        ((1 << 126) | 5, (1 << 62) + 1),
        // Last eligible divisor and the next two full-width divisors.
        ((1 << 126) | (1 << 63), (1 << 63) - 1),
        ((1 << 126) | (1 << 63), 1 << 63),
        ((1 << 126) | (1 << 63), (1 << 63) + 1),
    ];
    for f in [FORMATS[2], FORMATS[3]] {
        for op in OPS {
            let bytes = f.bytes(op);
            let mut run = guest(f, &bytes);
            for (a, b) in cases {
                let signs = [
                    (a, b),
                    (a.wrapping_neg(), b),
                    (a, b.wrapping_neg()),
                    (a.wrapping_neg(), b.wrapping_neg()),
                ];
                for &(x, y) in &signs[..if f.signed { 4 } else { 1 }] {
                    assert_eq!(
                        run(x, y),
                        reference(f, op, x, y),
                        "{} {op} on {x:#x}, {y:#x}",
                        f.ty
                    );
                }
            }
        }
    }
}

#[test]
fn missing_equality_and_borrow_have_real_counterexamples() {
    let f = FORMATS[2];
    let bytes = f.bytes("x / y");
    let kernel = Kernel::read(&bytes);
    let mut original = guest(f, &bytes);
    for (pc, a, b) in [
        (kernel.compare, (1u128 << 64) + 2, (1u128 << 63) + 1),
        (kernel.borrow, 1u128 << 127, (1u128 << 64) - 1),
    ] {
        let mut changed = bytes.clone();
        changed[pc] = 0x56;
        let mut mutant = guest(f, &changed);
        let expected = Answer::Value(a / b);
        assert_eq!(original(a, b), expected);
        assert_ne!(mutant(a, b), expected);
    }
}

#[test]
fn the_wrong_checked_guard_and_one_extra_bit_are_detected_at_the_boundary() {
    let f = FORMATS[2];
    let op = "x.checked_div(y)";
    let bytes = f.bytes(op);
    let k = Kernel::read(&bytes);
    let mut guard = None;
    for p in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = p.unwrap() {
            if !body.range().contains(&k.block.start) {
                continue;
            }
            let mut reader = body.get_operators_reader().unwrap();
            while reader.original_position() < k.native[0] {
                if let Op::I64Const { value: 4 } = reader.read().unwrap() {
                    let pos = reader.original_position();
                    assert!(matches!(reader.read().unwrap(), Op::I64GeU));
                    assert!(guard.replace(pos).is_none());
                }
            }
        }
    }
    let mut wrong = bytes.clone();
    wrong[guard.unwrap()] = 0x56; // mode > 4 rejects checked quotient on a zero divisor
    assert_eq!(solver_for(mismatch(f, &wrong, op)).check(), SatResult::Sat);
    assert_eq!(guest(f, &bytes)(0, 0), Answer::Absent);
    assert_eq!(guest(f, &wrong)(0, 0), Answer::Trap);

    // Both counted loops share the initial count. Exercise the restoring
    // path with a full-width remainder so normalization keeps this count.
    let before = k.initial;
    assert_eq!(&bytes[before..before + 5], &[0x42, 0xc0, 0, 0x21, 9]);
    let mut extra = bytes.clone();
    extra[before + 1] = 0xc1;
    assert_eq!(solver_for(mismatch(f, &extra, op)).check(), SatResult::Sat);
    let a = 1u128 << 127;
    let d = u128::from(u64::MAX);
    assert_eq!(guest(f, &bytes)(a, d), Answer::Value(1 << 63));
    assert_ne!(guest(f, &extra)(a, d), Answer::Value(1 << 63));
}
