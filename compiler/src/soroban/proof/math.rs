//! Mathematical integers with explicit traps at every checked operation.
//! Bitwise operations use the operand width, including signed right shifts.
use super::*;

mod aggregate;
mod reply;
mod tuple;

pub(super) fn range(v: &Value) -> Option<Bool> {
    let (lo, hi) = match &v.ty {
        Ty::Bool => ("0".to_owned(), "1".to_owned()),
        Ty::Void => return Some(v.raw.eq(0)),
        // Errors are raw Vals. Reading both halves must determine the
        // same word that a derived TryFrom implementation compares.
        Ty::Error | Ty::InvokeError | Ty::ScError => Ty::U64.bounds(),
        Ty::CodecError => Ty::U32.bounds(),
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
        // Opaque object IDs and literal interning order have no ordering
        // semantics. Quantify over all total orders of their identities
        // by assigning arbitrary ranks and breaking ties by identity. Equal
        // values share a rank. For concrete byte strings we also know the
        // SDK's exact lexicographic order.
        let (lt, gt) = if matches!(op, "<" | "<=" | ">" | ">=" | "min" | "max")
            && a.ty.integer().is_none()
            && !matches!(a.ty, Ty::Bool | Ty::Char)
        {
            let rank = |v: &Value| function(&format!("ord_{:?}", v.ty), std::slice::from_ref(v));
            let (rx, ry) = (rank(a), rank(b));
            let less = any(&[rx.lt(&ry), all(&[rx.eq(&ry), x.lt(y)])]);
            if let (Term::Bytes(l), Term::Bytes(r)) = (&*a.term, &*b.term) {
                self.domain.push(less.eq(boolean(l < r)));
            }
            let greater = all(&[less.not(), x.ne(y)]);
            (less, greater)
        } else {
            (x.lt(y), x.gt(y))
        };
        let compare = match op {
            "==" => Some(x.eq(y)),
            "!=" => Some(x.ne(y)),
            "<" => Some(lt.clone()),
            "<=" => Some(gt.not()),
            ">" => Some(gt.clone()),
            ">=" => Some(lt.not()),
            _ => None,
        };
        if matches!(op, "min" | "max") {
            // A single strict comparison keeps the first minimum and
            // the last maximum, even when equal values have different
            // SDK handles. Retain the explicit split for unsigned sums.
            let (yes, no) = if op == "min" { (b, a) } else { (a, b) };
            return if matches!(a.ty.integer(), Some((_, false))) {
                Value::branch(&gt, yes, no)
            } else {
                Value::choose(&gt, yes, no)
            };
        }
        let term = Rc::new(Term::Binary(op.to_owned(), a.clone(), b.clone()));
        if let Some(test) = compare {
            let mut value = Value::boolean(test);
            value.term = term;
            return value;
        }
        let (bits, signed) = ty.integer().unwrap();
        let raw = match op {
            "midpoint" => {
                let sum = x + y;
                let half = sum
                    .lt(0)
                    .ite(&sum.unary_minus().div(2).unary_minus(), &sum.div(2));
                return Value::atom(ty.clone(), half);
            }
            "abs_diff" => return Value::atom(ty.clone(), x.lt(y).ite(&(y - x), &(x - y))),
            "saturating_add" | "saturating_sub" | "saturating_mul" => {
                // Specify clamping over mathematical integers. The Wasm
                // implementation uses bounded words and overflow flags.
                let exact = match op {
                    "saturating_add" => x + y,
                    "saturating_sub" => x - y,
                    _ => x * y,
                };
                let (min, max) = ty.bounds();
                let lo = min.parse::<Int>().unwrap();
                let hi = max.parse::<Int>().unwrap();
                let clamped = exact.lt(&lo).ite(&lo, &exact.gt(&hi).ite(&hi, &exact));
                return Value::atom(ty.clone(), clamped);
            }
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
            local_bits: None,
        };
        // A fixed-width bitvector interpreted at that same signedness
        // already lies in range. The U32 byte-mask fast path is a remainder
        // modulo 256. Keep the separate guard on the amount of every shift.
        if !matches!(op, "&" | "|" | "^" | "<<" | ">>")
            && (self.phase == Phase::Body || self.trial.is_some())
        {
            self.guard(active, range(&value).unwrap());
        }
        value
    }

    // Option and Result use the value's own wire representation. A dynamic
    // payload can have the reserved tag, even through another wrapper.
    pub(super) fn has_wire_tag(&self, value: &Value, tag: &Ty) -> Bool {
        self.wire_tag_in(value, tag, &mut 256)
    }

    // A selected value can contain a typed constant on one side and a
    // wire input on the other. Preserve the condition for both sentinels.
    // Shared subtrees can otherwise grow exponentially. If we run out of
    // steps fall back to the ordinary opaque predicate on the subtree.
    fn wire_tag_in(&self, value: &Value, tag: &Ty, remaining: &mut usize) -> Bool {
        if let Term::Wrapped(inner) = value.term.as_ref() {
            return self.wire_tag_in(inner, tag, remaining);
        }
        match (&value.ty, tag) {
            (Ty::Val, _) => {
                if let (Ty::Void | Ty::Error, Some(bits)) = (tag, value.sentinel_word()) {
                    return if *tag == Ty::Error {
                        bits.modulo(256).eq(3)
                    } else {
                        bits.eq(2)
                    };
                }
                if let Term::Choice(c, a, b) = value.term.as_ref() {
                    if *remaining > 0 {
                        *remaining -= 1;
                        return c.ite(
                            &self.wire_tag_in(a, tag, remaining),
                            &self.wire_tag_in(b, tag, remaining),
                        );
                    }
                }
                function(&format!("accepts_{tag:?}"), std::slice::from_ref(value)).ne(0)
            }
            (Ty::Named(name), Ty::Error) => {
                boolean(matches!(self.program.defs.types[name], Data::Enum(_, true)))
            }
            (Ty::Option(_), Ty::Void) | (Ty::Result(..), Ty::Error) => value.present().not(),
            (Ty::Option(t), Ty::Error) | (Ty::Result(t, _), Ty::Void) => {
                let raw = function(&format!("unbox_{t:?}"), std::slice::from_ref(value));
                let inner = Value::atom(*t.clone(), raw);
                all(&[value.present(), self.wire_tag_in(&inner, tag, remaining)])
            }
            _ => boolean(&value.ty == tag),
        }
    }

    pub(super) fn failure(&mut self, error: &Value, ret: &Ty, active: &Bool) -> Value {
        let raw = function(&format!("err_{:?}", error.ty), std::slice::from_ref(error));
        let mut value = Value::atom(ret.clone(), raw);
        value.term = Rc::new(Term::Failure);
        if self.program.defs.forwards_val(ret) || self.sparse_result(ret) {
            value.local_bits = Some(if error.ty == Ty::Error {
                error.raw.clone()
            } else {
                &error.raw * (1i64 << 32) + 3
            });
        }
        self.domain.push(value.present().not());
        if let Some(valid) = self.recheck(&value) {
            // Constructing Err(E) already supplies a declared variant.
            self.domain.push(active.implies(valid));
        }
        let code = function(
            &format!("unbox_{:?}", error.ty),
            std::slice::from_ref(&value),
        );
        self.domain.push(code.eq(&error.raw));
        value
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
                local_bits: None,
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
        // Vec::to_vals checks the outer Vec tag and returns the original
        // object. As with Vec::<Val>::from_val, retain the actual writes,
        // even malformed elements. A read may refresh an object's handle.
        if !wrap && matches!((&v.ty, to), (Ty::Vec(_), Ty::Vec(t)) if **t == Ty::Val) {
            return collections::vector_view(v, to);
        }
        if let Some(reply) = self.reply_conversion(v, to, active, wrap) {
            return reply;
        }
        if v.ty == Ty::Val && !wrap {
            // Only a value boxed with the same type is known to pass the
            // runtime downcast. A dynamic input may carry a different tag.
            if let Term::Wrapped(inner) = &*v.term {
                if &inner.ty == to {
                    if let Some(valid) = self.recheck(inner) {
                        self.guard(active, valid);
                    }
                    let mut value = inner.clone();
                    value.local_bits = v.local_bits.clone();
                    return value;
                }
                if let Some(view) = self.vector_projection(v, inner, to) {
                    return view;
                }
                if let Some(valid) = self.layout_probe(inner, to) {
                    self.guard(active, valid);
                    return self.input(
                        to,
                        function(&format!("unbox_{to:?}"), std::slice::from_ref(v)),
                    );
                }
                if matches!(
                    (&inner.ty, to),
                    (Ty::Address, Ty::MuxedAddress)
                        | (Ty::BytesN(_) | Ty::Bytes, Ty::BytesN(_) | Ty::Bytes)
                ) {
                    return self.convert(inner, to, active, false);
                }
                if let (Some(a), Some(b)) = (self.aggregate_tag(&inner.ty), self.aggregate_tag(to))
                {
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
        let mut forwarded = None;
        if matches!(to, Ty::Option(_) | Ty::Result(..)) {
            let tag = if matches!(to, Ty::Option(_)) {
                Ty::Void
            } else {
                Ty::Error
            };
            if tag == Ty::Void && self.program.defs.forwards_val(to) {
                // A local Some(Void) is observable as None on the wire.
                // Result<Val, E> has a distinct Error test and conversion
                // policy in reply_conversion above.
                let reserved = self.has_wire_tag(v, &tag);
                let absent = Value::constant(to.clone(), "0");
                forwarded = Some((reserved, absent));
            } else {
                let collision = self.has_wire_tag(v, &tag);
                if collision.simplify().as_bool() != Some(false) {
                    self.guard(active, collision.not());
                }
            }
        }
        // BytesN<N> and Bytes serialize to the same ScVal for the same
        // octets. Width is checked on a typed read, never stored as a tag.
        let source = if *to == Ty::Val && matches!(v.ty, Ty::BytesN(_)) {
            &Ty::Bytes
        } else {
            &v.ty
        };
        let name = format!("box_{to:?}_{source:?}");
        let mut wrapped = Value::atom(to.clone(), function(&name, std::slice::from_ref(v)));
        wrapped.term = Rc::new(Term::Wrapped(v.clone()));
        if *to == Ty::Val {
            wrapped.local_bits = v.local_bits.clone();
        }
        let decoded = function(&format!("unbox_{:?}", v.ty), std::slice::from_ref(&wrapped));
        let recheck = self.recheck(v);
        if let Some(valid) = &recheck {
            self.domain
                .push(all(&[active.clone(), valid.clone()]).implies(decoded.eq(&v.raw)));
        } else {
            self.domain.push(decoded.eq(&v.raw));
        }
        if *to == Ty::Val {
            // Equal boxed vectors have the same number of entries. This
            // remains true when one key was written as an SDK tuple and
            // another as a tagged enum. A vector element need not decode.
            let width = match &v.ty {
                Ty::Tuple(parts) => Some(Int::from(parts.len() as u64)),
                Ty::Vec(_) => Some(collections::len(v)),
                Ty::Named(name) => match self.program.defs.types.get(name) {
                    Some(Data::TupleStruct(parts)) => Some(Int::from(parts.len() as u64)),
                    _ => None,
                },
                _ => None,
            };
            if let Some(width) = width {
                let observed = function("boxed_vector_width", std::slice::from_ref(&wrapped));
                self.domain.push(active.implies(observed.eq(width)));
            }
            let valid = function(
                &format!("accepts_{:?}", v.ty),
                std::slice::from_ref(&wrapped),
            );
            if let Some(check) = &recheck {
                self.domain.push(active.implies(valid.ne(0).eq(check)));
            } else {
                self.domain.push(valid.ne(0));
            }
        }
        if matches!(to, Ty::Option(_) | Ty::Result(..)) {
            if let (Some(valid), Some(inner)) = (self.recheck(&wrapped), recheck) {
                self.domain.push(active.implies(valid.eq(inner)));
            }
            self.domain.push(wrapped.present())
        }
        if let Some((reserved, absent)) = forwarded {
            Value::choose(&reserved, &absent, &wrapped)
        } else {
            wrapped
        }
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
        Ty::U8 => &Ty::I8,
        Ty::U16 => &Ty::I16,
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
