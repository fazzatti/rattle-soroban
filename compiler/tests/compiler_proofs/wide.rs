//! Small values hold 56 bits in a Val. For an object the host supplies
//! one or two unconstrained 64-bit words. Model all failures of these
//! calls and compare their guards, handles, and high/low word order.
use super::*;
use wasm::{Event, Reply};

#[path = "wide/carry.rs"]
mod carry;
#[path = "wide/ceiling.rs"]
mod ceiling;
#[path = "wide/distances.rs"]
mod distances;
#[path = "wide/division.rs"]
mod division;
#[path = "wide/headroom.rs"]
mod headroom;
#[path = "wide/immediates256.rs"]
mod immediates256;
#[path = "wide/logarithm.rs"]
mod logarithm;
#[path = "wide/order.rs"]
mod order;
#[path = "wide/product_bounded.rs"]
mod product_bounded;
#[path = "wide/product_tuple.rs"]
mod product_tuple;
#[path = "wide/root.rs"]
mod root;
#[path = "wide/rotate.rs"]
mod rotate;
#[path = "wide/scale.rs"]
mod scale;
#[path = "wide/tuple.rs"]
mod tuple;

#[derive(Clone, Copy)]
struct Format {
    ty: &'static str,
    width: u32,
    signed: bool,
    small: u64,
    object: u32,
    imports: &'static [(&'static str, &'static str, usize)],
}

// Frozen independently from the compiler catalog, using Tag and env.json
// from soroban-env-common 30.0.1.
const FORMATS: [Format; 4] = [
    Format {
        ty: "u64",
        width: 64,
        signed: false,
        small: 6,
        object: 64,
        imports: &[("i", "0", 1), ("i", "_", 1)],
    },
    Format {
        ty: "i64",
        width: 64,
        signed: true,
        small: 7,
        object: 65,
        imports: &[("i", "2", 1), ("i", "1", 1)],
    },
    Format {
        ty: "u128",
        width: 128,
        signed: false,
        small: 10,
        object: 68,
        imports: &[("i", "4", 1), ("i", "5", 1), ("i", "3", 2)],
    },
    Format {
        ty: "i128",
        width: 128,
        signed: true,
        small: 11,
        object: 69,
        imports: &[("i", "7", 1), ("i", "8", 1), ("i", "6", 2)],
    },
];

struct Trace {
    trap: Bool,
    events: Vec<Event>,
    replies: Vec<Reply>,
}

impl Trace {
    fn call(&mut self, import: usize, guard: Bool, args: &[BV]) -> BV {
        let n = self.events.len();
        let value = BV::new_const(format!("reply{n}"), 64);
        let failed = Bool::new_const(format!("failed{n}"));
        let enabled = Bool::and(&[self.trap.not(), guard]);
        self.trap = Bool::or(&[
            self.trap.clone(),
            Bool::and(&[enabled.clone(), failed.clone()]),
        ]);
        self.events.push(Event {
            enabled,
            args: args.to_vec(),
            memory: wasm::empty_memory(),
        });
        self.replies.push(Reply {
            import,
            word: value.clone(),
            trap: failed,
        });
        value
    }

    fn counterexample(self, actual: Outcome, events: &[Event], expected: BV) -> Bool {
        assert_eq!(events.len(), self.events.len());
        let mut differences = vec![inequivalence(
            actual,
            Outcome {
                word: expected,
                trap: self.trap,
            },
        )];
        for (observed, wanted) in events.iter().zip(self.events) {
            differences.push(observed.enabled.xor(&wanted.enabled));
            assert_eq!(observed.args.len(), wanted.args.len());
            for (a, b) in observed.args.iter().zip(wanted.args) {
                differences.push(Bool::and(&[wanted.enabled.clone(), a.ne(b)]));
            }
        }
        Bool::or(&differences)
    }
}

impl Format {
    fn immediate(self, x: &BV) -> Bool {
        x.extract(7, 0).eq(BV::from_u64(self.small, 8))
    }
    fn valid(self, x: &BV) -> Bool {
        Bool::or(&[self.immediate(x), x.extract(31, 0).eq(u32v(self.object))])
    }
    fn extend(self, x: &BV, bits: u32) -> BV {
        if self.signed {
            x.sign_ext(bits)
        } else {
            x.zero_ext(bits)
        }
    }
    fn unpack(self, x: &BV, t: &mut Trace) -> BV {
        let small = self.immediate(x);
        let low = t.call(0, small.not(), std::slice::from_ref(x));
        let full = if self.width == 64 {
            low
        } else {
            let high = t.call(1, small.not(), std::slice::from_ref(x));
            high.concat(low)
        };
        small.ite(&self.extend(&x.extract(63, 8), self.width - 56), &full)
    }
    fn pack(self, result: &BV, none: &Bool, t: &mut Trace) -> BV {
        let payload = result.extract(55, 0);
        let fits = self.extend(&payload, self.width - 56).eq(result);
        self.encode_with_fit(result, none, t, fits)
    }
    fn encode_with_fit(self, result: &BV, none: &Bool, t: &mut Trace, fits: Bool) -> BV {
        let inline = result.extract(55, 0).concat(BV::from_u64(self.small, 8));
        let pieces = if self.width == 64 {
            vec![result.clone()]
        } else {
            vec![result.extract(127, 64), result.extract(63, 0)]
        };
        let object = t.call(
            self.imports.len() - 1,
            Bool::and(&[none.not(), fits.not()]),
            &pieces,
        );
        none.ite(&word(2), &fits.ite(&inline, &object))
    }

    fn bytes(self, op: &str) -> Vec<u8> {
        let name = self.ty;
        let ret = if op.contains("checked") {
            format!("Option<{name}>")
        } else {
            name.to_owned()
        };
        compile(&format!("x:{name},y:{name}"), &ret, op)
    }

    fn obligation(self, bytes: &[u8], op: &str) -> Bool {
        let x = BV::new_const("x", 64);
        let y = BV::new_const("y", 64);
        let mut trace = Trace {
            trap: Bool::and(&[self.valid(&x), self.valid(&y)]).not(),
            events: vec![],
            replies: vec![],
        };
        let a = self.extend(&self.unpack(&x, &mut trace), 1);
        let b = self.extend(&self.unpack(&y, &mut trace), 1);
        // Compute the mathematical answer with one extra bit, independently
        // of carry, borrow and overflow flags in the emitted instruction stream.
        let exact = match op {
            "x & y" => a.bvand(&b),
            "x | y" => a.bvor(&b),
            "x ^ y" => a.bvxor(&b),
            "x + y" | "x.checked_add(y)" | "x.wrapping_add(y)" | "x.saturating_add(y)" => {
                a.bvadd(&b)
            }
            "x - y" | "x.checked_sub(y)" | "x.wrapping_sub(y)" | "x.saturating_sub(y)" => {
                a.bvsub(&b)
            }
            _ => panic!("unknown wide kernel"),
        };
        let result = exact.extract(self.width - 1, 0);
        let overflow = self.extend(&result, 1).ne(&exact);
        let none = if op.contains("checked") {
            overflow.clone()
        } else {
            Bool::from_bool(false)
        };
        if matches!(op, "x + y" | "x - y") {
            trace.trap = Bool::or(&[trace.trap, overflow.clone()]);
        }
        let result = if op.contains("saturating") {
            let zero = BV::from_u64(0, self.width);
            // The extra bit of the exact result gives the direction
            // independently of the Wasm XOR and carry checks.
            let negative = exact.extract(self.width, self.width).eq(BV::from_u64(1, 1));
            let limit = if self.signed {
                let min = BV::from_u64(1, self.width)
                    .bvshl(BV::from_u64(u64::from(self.width - 1), self.width));
                negative.ite(&min, &min.bvnot())
            } else if op.contains("sub") {
                zero
            } else {
                zero.bvnot()
            };
            overflow.ite(&limit, &result)
        } else {
            result
        };
        let expected = self.pack(&result, &none, &mut trace);
        let module = Module::with_imports(bytes, self.imports);
        let (out, calls) = module.scripted("run", &[x, y], &trace.replies);
        trace.counterexample(out, &calls, expected)
    }
}

#[test]
fn word_carries_borrows_and_checked_overflow_cross_the_host_abi() {
    for f in FORMATS {
        for expr in [
            "x + y",
            "x - y",
            "x.checked_add(y)",
            "x.checked_sub(y)",
            "x.wrapping_add(y)",
            "x.wrapping_sub(y)",
            "x.saturating_add(y)",
            "x.saturating_sub(y)",
        ] {
            unsat(
                &format!("{}: {expr}", f.ty),
                f.obligation(&f.bytes(expr), expr),
            );
        }
    }
}

#[test]
fn signed_and_unsigned_bit_operations_return_the_right_storage_form() {
    for f in FORMATS {
        for expr in ["x & y", "x | y", "x ^ y"] {
            unsat(
                &format!("{}: {expr}", f.ty),
                f.obligation(&f.bytes(expr), expr),
            );
        }
    }
}

#[test]
fn swapped_host_limbs_have_a_counterexample() {
    let f = FORMATS[3];
    let expr = "x.wrapping_add(y)";
    let mut bad = f.bytes(expr);
    // local.get 1, local.get 0, call obj_from_i128_pieces
    let pattern = [0x20, 1, 0x20, 0, 0x10, 2];
    let positions = bad
        .windows(pattern.len())
        .enumerate()
        .filter_map(|(i, w)| (w == pattern).then_some(i))
        .collect::<Vec<_>>();
    assert_eq!(positions.len(), 1);
    bad.swap(positions[0] + 1, positions[0] + 3);
    let solver = solver_for(f.obligation(&bad, expr));
    assert_eq!(solver.check(), SatResult::Sat);
}
