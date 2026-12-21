//! Mathematical integers with explicit traps at every checked operation.
//! Bitwise operations use the operand width, including signed right shifts.
use super::*;

pub(super) fn range(v: &Value) -> Option<Bool> {
    let (lo, hi) = match &v.ty {
        Ty::Bool => ("0".to_owned(), "1".to_owned()),
        Ty::Void => return Some(v.raw.eq(0)),
        t => {
            t.integer()?;
            t.bounds()
        }
    };
    Some(all(&[
        v.raw.ge(lo.parse::<Int>().unwrap()),
        v.raw.le(hi.parse::<Int>().unwrap()),
    ]))
}

// Reducing modulo 2^N keeps the low N bits even for negative inputs.
// A signed destination interprets its top bit as a negative weight.
pub(super) fn truncate(ty: &Ty, raw: &Int) -> Value {
    let (bits, signed) = ty.integer().unwrap();
    let modulus: Int = (ethnum::U256::ONE << bits).to_string().parse().unwrap();
    let low = raw.modulo(&modulus);
    let result = if signed {
        low.gt(ty.bounds().1.parse::<Int>().unwrap())
            .ite(&(&low - modulus), &low)
    } else {
        low
    };
    Value::atom(ty.clone(), result)
}

impl Execution<'_> {
    pub(super) fn arithmetic(
        &mut self,
        op: &str,
        a: &Value,
        b: &Value,
        ty: &Ty,
        active: &Bool,
    ) -> Value {
        let x = &a.raw;
        let y = &b.raw;
        let compare = match op {
            "==" => Some(x.eq(y)),
            "!=" => Some(x.ne(y)),
            "<" => Some(x.lt(y)),
            "<=" => Some(x.le(y)),
            ">" => Some(x.gt(y)),
            ">=" => Some(x.ge(y)),
            _ => None,
        };
        if matches!(op, "min" | "max") {
            let keep = if op == "min" { x.lt(y) } else { x.gt(y) };
            return Value::choose(&keep, a, b);
        }
        let term = Rc::new(Term::Binary(op.to_owned(), a.clone(), b.clone()));
        if let Some(test) = compare {
            let mut value = Value::boolean(test);
            value.term = term;
            return value;
        }
        let (bits, signed) = ty.integer().unwrap();
        let raw = match op {
            "wrapping_add" => return truncate(ty, &(x + y)),
            "wrapping_sub" => return truncate(ty, &(x - y)),
            "wrapping_mul" => return truncate(ty, &(x * y)),
            "wrapping_pow" => return modular_power(x, y, ty),
            "pow" => {
                // A larger exponent only fits for -1, 0 and 1. For those
                // bases a positive exponent is determined by its parity.
                let big = y.ge(bits as i64);
                self.guard(active, any(&[big.not(), all(&[x.ge(-1), x.le(1)])]));
                let reduced = big.ite(&(y.modulo(2) + 2), y);
                let mut base = x.clone();
                let mut value = Int::from(1);
                for bit in 0..bits.ilog2() {
                    let odd = reduced.div(1i64 << bit).modulo(2).eq(1);
                    value = odd.ite(&(&value * &base), &value);
                    base = &base * &base;
                }
                value.simplify()
            }
            "+" => x + y,
            "-" => x - y,
            "*" => x * y,
            // A low-byte mask on an unsigned word is exactly reduction
            // modulo 256. Keeping this in integer arithmetic avoids a wide
            // bit-vector conversion for every iteration of a byte loop.
            "&" if *ty == Ty::U32 && y.as_u64() == Some(255) => x.modulo(Int::from(256)),
            "/" | "%" | "rem_euclid" => {
                self.guard(active, y.ne(0));
                if (self.phase == Phase::Body || self.trial.is_some()) && signed {
                    self.guard(
                        active,
                        any(&[x.ne(ty.bounds().0.parse::<Int>().unwrap()), y.ne(-1)]),
                    );
                }
                let abs = |v: &Int| v.ge(0).ite(v, &v.unary_minus());
                if op == "%" && signed && bits < 256 {
                    let magnitude = abs(x).modulo(abs(y));
                    x.lt(0).ite(&magnitude.unary_minus(), &magnitude)
                } else if op != "/" {
                    x.modulo(y)
                } else {
                    let q = abs(x).div(abs(y));
                    x.lt(0).xor(y.lt(0)).ite(&q.unary_minus(), &q)
                }
            }
            _ => {
                let lhs = x.to_ast(bits);
                let rhs = y.to_ast(bits);
                if matches!(op, "<<" | ">>") {
                    self.guard(active, y.lt(bits as i64));
                }
                match op {
                    "&" => lhs.bvand(rhs),
                    "|" => lhs.bvor(rhs),
                    "^" => lhs.bvxor(rhs),
                    "<<" => lhs.bvshl(rhs),
                    ">>" if signed => lhs.bvashr(rhs),
                    _ => lhs.bvlshr(rhs),
                }
                .to_int(signed)
            }
        };
        let value = Value {
            raw,
            ty: ty.clone(),
            term,
        };
        if self.phase == Phase::Body || self.trial.is_some() {
            self.guard(active, range(&value).unwrap());
        }
        value
    }

    // Option and Result use the value's own wire representation. A dynamic
    // payload can have the reserved tag, even through another wrapper.
    pub(super) fn has_wire_tag(&self, value: &Value, tag: &Ty) -> Bool {
        if let Term::Wrapped(inner) = value.term.as_ref() {
            return self.has_wire_tag(inner, tag);
        }
        match (&value.ty, tag) {
            (Ty::Val, _) => {
                function(&format!("accepts_{tag:?}"), std::slice::from_ref(value)).ne(0)
            }
            (Ty::Named(name), Ty::Error) => {
                boolean(matches!(self.program.defs.types[name], Data::Enum(_, true)))
            }
            (Ty::Option(_), Ty::Void) | (Ty::Result(..), Ty::Error) => value.present().not(),
            (Ty::Option(t), Ty::Error) | (Ty::Result(t, _), Ty::Void) => {
                let raw = function(&format!("unbox_{t:?}"), std::slice::from_ref(value));
                let inner = Value::atom(*t.clone(), raw);
                all(&[value.present(), self.has_wire_tag(&inner, tag)])
            }
            _ => boolean(&value.ty == tag),
        }
    }

    pub(super) fn convert(&mut self, v: &Value, to: &Ty, active: &Bool, wrap: bool) -> Value {
        if &v.ty == to {
            return v.clone();
        }
        if v.ty.integer().is_some() && to.integer().is_some() {
            let out = Value {
                ty: to.clone(),
                raw: v.raw.clone(),
                term: v.term.clone(),
            };
            if self.phase == Phase::Body || self.trial.is_some() {
                self.guard(active, range(&out).unwrap())
            }
            return out;
        }
        if matches!(
            (&v.ty, to),
            (Ty::BytesN(_) | Ty::Bytes, Ty::BytesN(_) | Ty::Bytes)
        ) {
            let mut bytes = v.clone();
            bytes.ty = to.clone();
            self.bytes_cast(v, &bytes, active);
            return bytes;
        }
        if v.ty == Ty::Val && !wrap {
            // Only a value boxed with the same type is known to pass the
            // runtime downcast. A dynamic input may carry a different tag.
            if let Term::Wrapped(inner) = &*v.term {
                if &inner.ty == to {
                    return inner.clone();
                }
                if matches!(
                    (&inner.ty, to),
                    (Ty::Address, Ty::MuxedAddress)
                        | (Ty::BytesN(_) | Ty::Bytes, Ty::BytesN(_) | Ty::Bytes)
                ) {
                    return self.convert(inner, to, active, false);
                }
                if let (Some(a), Some(b)) = (inner.ty.tag(), to.tag()) {
                    if a != b && !matches!((&inner.ty, to), (Ty::MuxedAddress, Ty::Address)) {
                        self.guard(active, boolean(false));
                    }
                }
            }
            let valid = function(&format!("accepts_{to:?}"), std::slice::from_ref(v));
            self.guard(active, valid.ne(0));
            return self.input(
                to,
                function(&format!("unbox_{to:?}"), std::slice::from_ref(v)),
            );
        }
        if matches!(to, Ty::Option(_) | Ty::Result(..)) {
            let tag = if matches!(to, Ty::Option(_)) {
                Ty::Void
            } else {
                Ty::Error
            };
            let collision = self.has_wire_tag(v, &tag);
            if collision.simplify().as_bool() != Some(false) {
                self.guard(active, collision.not());
            }
        }
        let name = format!("box_{to:?}_{:?}", v.ty);
        let mut wrapped = Value::atom(to.clone(), function(&name, std::slice::from_ref(v)));
        wrapped.term = Rc::new(Term::Wrapped(v.clone()));
        let decoded = function(&format!("unbox_{:?}", v.ty), std::slice::from_ref(&wrapped));
        self.domain.push(decoded.eq(&v.raw));
        if *to == Ty::Val {
            let valid = function(
                &format!("accepts_{:?}", v.ty),
                std::slice::from_ref(&wrapped),
            );
            self.domain.push(valid.ne(0));
        }
        if matches!(to, Ty::Option(_) | Ty::Result(..)) {
            self.domain.push(wrapped.present())
        }
        wrapped
    }
}

// Modular multiplication is associative even when high bits are discarded.
// Keep the entire exponent, including the high bit of u32::MAX.
fn modular_power(base: &Int, exponent: &Int, ty: &Ty) -> Value {
    let mut x = base.clone();
    let mut acc = Int::from(1);
    // Squaring a residue or its signed representative gives the same
    // low bits. Use the signed representative for intermediate factors
    // even on unsigned inputs. Z3 can otherwise erase nested reductions
    // and flatten the last square into a product of 2^31 operands.
    let factor = match ty {
        Ty::U32 => &Ty::I32,
        Ty::U64 => &Ty::I64,
        Ty::U128 => &Ty::I128,
        _ => ty,
    };
    for i in 0..32 {
        let bit = exponent.div(1i64 << i).modulo(2).eq(1);
        acc = bit.ite(&truncate(ty, &(&acc * &x)).raw, &acc);
        x = truncate(factor, &(&x * &x)).raw;
    }
    Value::atom(ty.clone(), acc.simplify())
}
