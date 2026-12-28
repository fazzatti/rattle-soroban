//! Width-specific specifications for the bit adapters. The reversal
//! model permutes individual bit slices, independent of Wasm's mask stages.
mod ascii;
mod escape;
mod utf8;
use super::*;
use z3::ast::BV;

pub(super) fn byte(value: &Value, key: &Value) -> Value {
    let width = value.ty.integer().unwrap().0;
    let shift = (&key.raw * Int::from(8)).to_ast(width);
    let byte = value.raw.to_ast(width).bvlshr(shift).extract(7, 0);
    Value::atom(Ty::U32, byte.to_int(false))
}

impl Execution<'_> {
    pub(super) fn bits(&mut self, op: &BitOp, args: &[Value], out: &Ty) -> Value {
        if let BitOp::Ascii(kind) = op {
            return ascii::evaluate(*kind, args, out);
        }
        let v = &args[0];
        if *op == BitOp::UnicodeWidth {
            return Value::atom(out.clone(), escape::width(&v.raw).simplify());
        }
        if *op == BitOp::EscapeAt {
            return Value::atom(out.clone(), escape::at(args).simplify());
        }
        if let BitOp::Sign { nonnegative } = op {
            return Value::boolean(if *nonnegative {
                v.raw.ge(0)
            } else {
                v.raw.lt(0)
            });
        }
        if *op == BitOp::DecodeLe {
            let width = out.integer().unwrap().0;
            let mut raw = Int::from(0);
            for i in (0..width / 8).rev() {
                let index = Value::constant(Ty::U32, &i.to_string());
                let byte = collections::at(v, &index, &Ty::U32);
                raw = raw * 256 + byte.raw.modulo(256);
            }
            return math::truncate(out, &raw);
        }
        let (width, signed) = v.ty.integer().unwrap();
        let bits = v.raw.to_ast(width);
        let bit = |i| bits.extract(i, i).eq(BV::from_u64(1, 1));
        let result = match op {
            BitOp::Rotate { left } => {
                let n = args[1].raw.to_ast(width);
                if *left {
                    bits.bvrotl(&n)
                } else {
                    bits.bvrotr(&n)
                }
                .to_int(signed)
            }
            BitOp::Utf8Prefix => {
                let status = utf8::status(&v.raw, (width / 8) as usize);
                return Value::atom(out.clone(), status.simplify());
            }
            BitOp::Root => {
                // A nonnegative integer in this interval is unique.
                let r = function("integer_sqrt", args);
                let next = &r + Int::from(1);
                let exact = all(&[r.ge(0), (&r * &r).le(&v.raw), (&next * &next).gt(&v.raw)]);
                self.domain.push(v.raw.ge(0).implies(exact));
                r
            }
            BitOp::Log | BitOp::CheckedLog { .. } => {
                // The generated guards require x > 0 and b >= 2. At most
                // width - 1 divisions can still have positive quotients.
                let base = if let BitOp::CheckedLog { decimal } = op {
                    Int::from(if *decimal { 10 } else { 2 })
                } else {
                    args[1].raw.clone()
                };
                let mut n = v.raw.clone();
                let mut log = Int::from(0);
                for _ in 1..width {
                    n = n.div(&base);
                    log += n.gt(0).ite(&Int::from(1), &Int::from(0));
                }
                if matches!(op, BitOp::CheckedLog { .. }) {
                    let positive = v.raw.gt(0);
                    let payload = Value::atom(Ty::U32, log.simplify());
                    let some = self.convert(&payload, out, &positive, true);
                    return Value::choose(&positive, &some, &Value::constant(out.clone(), "0"));
                }
                log
            }
            BitOp::Population => (0..width).fold(Int::from(0), |count, i| {
                count + bit(i).ite(&Int::from(1), &Int::from(0))
            }),
            BitOp::Leading | BitOp::Trailing => {
                (0..width).fold(Int::from(i64::from(width)), |count, i| {
                    let position = if *op == BitOp::Leading {
                        i
                    } else {
                        width - 1 - i
                    };
                    bit(position).ite(&Int::from(i64::from(width - 1 - i)), &count)
                })
            }
            BitOp::SwapBytes | BitOp::ReverseBits => {
                let step = if *op == BitOp::ReverseBits { 1 } else { 8 };
                let mut reversed = bits.extract(step - 1, 0);
                for i in 1..width / step {
                    reversed = reversed.concat(bits.extract((i + 1) * step - 1, i * step));
                }
                reversed.to_int(signed)
            }
            _ => {
                let args = vec![v.clone()];
                return Value {
                    ty: out.clone(),
                    raw: function(&format!("encode_le_{width}"), &args),
                    local_bits: None,
                    term: Rc::new(Term::Collection(
                        "little_endian".into(),
                        args,
                        Int::from(i64::from(width / 8)),
                    )),
                };
            }
        };
        Value::atom(out.clone(), result.simplify())
    }
}
