//! Keep intermediate products in Wasm words. Round-trip through the host
//! only for the operands and final result of each Rust primitive operation.
use super::*;
mod bounded;
mod carry;
use I::{I64Const as K, LocalGet as G, LocalSet as S};

type Limbs = [u32; 2];

impl Body<'_> {
    // The four 32-bit partial products fit in i64. Carry the low product
    // into one cross-product, then just its low half into the other. Both
    // sums are at most (2^32 - 1)^2 + (2^32 - 1).
    pub(super) fn split_product(&mut self, a: u32, b: u32) -> u32 {
        let [al, ah, bl, bh, t] = std::array::from_fn(|_| self.temp());
        for (word, low, high) in [(a, al, ah), (b, bl, bh)] {
            self.ops(&[
                G(word),
                I::I32WrapI64,
                I::I64ExtendI32U,
                S(low),
                G(word),
                K(32),
                I::I64ShrU,
                S(high),
            ]);
        }
        self.ops(&[
            G(al),
            G(bl),
            I::I64Mul,
            K(32),
            I::I64ShrU,
            G(ah),
            G(bl),
            I::I64Mul,
            I::I64Add,
            S(t),
            G(ah),
            G(bh),
            I::I64Mul,
            G(t),
            K(32),
            I::I64ShrU,
            I::I64Add,
            G(t),
            I::I32WrapI64,
            I::I64ExtendI32U,
            G(al),
            G(bh),
            I::I64Mul,
            I::I64Add,
            K(32),
            I::I64ShrU,
            I::I64Add,
            S(t),
        ]);
        t
    }

    // Count distinct static sites, not calls made in a loop. A single
    // multiplication, power, logarithm or root is smaller with an
    // inline split. A wide carrying product
    // already has the kernel or needs several cells on its own.
    fn share_upper_limb(&self) -> bool {
        let mut used = false;
        // A nested kernel is appended to the layout when first used.
        // Start there so subsequent cells find it before earlier callers.
        for helper in self.layout.helpers.iter().rev() {
            let c = match helper {
                Helper::MulHigh => return true,
                Helper::ArithmeticTuple(tuple) => {
                    let count = tuple.high_products();
                    if count > 1 || used && count == 1 {
                        return true;
                    }
                    used |= count == 1;
                    continue;
                }
                Helper::Typed(c) | Helper::Buffer(c) => c,
                _ => continue,
            };
            match (&c.op, c.args.first()) {
                (Op::CarryProduct(part), Some(Ty::U64 | Ty::U128))
                    if *part != CarryPart::Low || c.args[0] == Ty::U128 =>
                {
                    return true;
                }
                (
                    Op::Bits(BitOp::Log | BitOp::CheckedLog { decimal: true }),
                    Some(Ty::U128 | Ty::I128),
                ) => {}
                (
                    Op::Arithmetic(op) | Op::Optional(Optional::Arithmetic(op)),
                    Some(Ty::U128 | Ty::I128),
                ) if matches!(op.as_str(), "*" | "wrapping_mul" | "pow" | "wrapping_pow") => {}
                _ => continue,
            }
            if used {
                return true;
            }
            used = true;
        }
        false
    }

    pub(super) fn high_product(&mut self, a: u32, b: u32) -> u32 {
        if !self.share_upper_limb() {
            return self.split_product(a, b);
        }
        let high = self.temp();
        self.ops(&[G(a), G(b)]);
        self.invoke(Helper::MulHigh);
        self.ops(&[S(high)]);
        high
    }

    // Use unsigned magnitudes for checked products. Wrapping products
    // need only the low 128 bits, regardless of signedness.
    fn product(&mut self, [a, ah]: Limbs, [b, bh]: Limbs, wrapping: bool) -> Limbs {
        if !wrapping {
            // Two nonzero high limbs force a magnitude >= 2^128.
            // Fail before computing either half of the low product.
            self.ops(&[G(ah), K(0), I::I64Ne, G(bh), K(0), I::I64Ne, I::I32And]);
            self.trap_if();
        }
        let low = self.temp();
        self.ops(&[G(a), G(b), I::I64Mul, S(low)]);
        let high = self.high_product(a, b);
        if wrapping {
            self.ops(&[
                G(high),
                G(a),
                G(bh),
                I::I64Mul,
                I::I64Add,
                G(ah),
                G(b),
                I::I64Mul,
                I::I64Add,
                S(high),
            ]);
        } else {
            // At most one cross-product contributes. Detect overflow
            // in that product and in its addition to the carry.
            let [top, other, cross] = std::array::from_fn(|_| self.temp());
            self.ops(&[
                G(ah),
                G(bh),
                I::I64Or,
                I::LocalTee(top),
                K(0),
                I::I64Ne,
                I::If(Block::Empty),
                G(a),
                G(b),
                G(ah),
                I::I64Eqz,
                I::Select,
                S(other),
                G(top),
                G(other),
                I::I64Mul,
                I::LocalTee(cross),
                G(top),
                I::I64DivU,
                G(other),
                I::I64Ne,
                G(high),
                G(cross),
                I::I64Add,
                I::LocalTee(high),
                G(cross),
                I::I64LtU,
                I::I32Or,
            ]);
            self.trap_if();
            self.ops(&[I::End]);
        }
        [low, high]
    }

    pub(super) fn negate_if(&mut self, [lo, hi]: Limbs) {
        self.ops(&[
            I::If(Block::Empty),
            K(0),
            G(hi),
            I::I64Sub,
            G(lo),
            K(0),
            I::I64Ne,
            I::I64ExtendI32U,
            I::I64Sub,
            S(hi),
            K(0),
            G(lo),
            I::I64Sub,
            S(lo),
            I::End,
        ]);
    }

    // For signed results 2^127 is representable only with a negative sign.
    pub(super) fn restore_sign(&mut self, parts: Limbs, negative: u32) {
        let [lo, hi] = parts;
        self.ops(&[
            G(hi),
            K(i64::MIN),
            I::I64GtU,
            G(hi),
            K(i64::MIN),
            I::I64Eq,
            G(lo),
            K(0),
            I::I64Ne,
            G(negative),
            I::I64Eqz,
            I::I32Or,
            I::I32And,
            I::I32Or,
        ]);
        self.trap_if();
        self.ops(&[G(negative), I::I32WrapI64]);
        self.negate_if(parts);
    }

    pub(super) fn multiply128(&mut self, ty: &Ty, signed: bool, wrapping: bool) {
        let mut a = [self.limb(0, ty, 0), self.limb(0, ty, 1)];
        let mut b = [self.limb(1, ty, 0), self.limb(1, ty, 1)];
        // Magnitudes are formed in place. Keep a tuple's original
        // operands intact for later operations, including on failure.
        if self.shared_limbs.is_some() && signed && !wrapping {
            for limb in a.iter_mut().chain(&mut b) {
                let copy = self.temp();
                self.ops(&[G(*limb), S(copy)]);
                *limb = copy;
            }
        }
        let negative = self.temp();
        if signed && !wrapping {
            self.ops(&[G(a[1]), G(b[1]), I::I64Xor, K(63), I::I64ShrU, S(negative)]);
            for arg in [a, b] {
                self.ops(&[G(arg[1]), K(0), I::I64LtS]);
                self.negate_if(arg);
            }
        }
        let result = self.product(a, b, wrapping);
        if signed && !wrapping {
            self.restore_sign(result, negative);
        }
        self.encode_words(&result, ty);
    }

    pub(super) fn power(&mut self, ty: &Ty, wrapping: bool) {
        let (bits, signed) = ty.integer().unwrap();
        self.ops(&[G(1), K(32), I::I64ShrU, S(1)]);
        if bits == 128 {
            let base = [self.limb(0, ty, 0), self.limb(0, ty, 1)];
            let negative = self.temp();
            if signed && !wrapping {
                self.ops(&[G(base[1]), K(63), I::I64ShrU, G(1), I::I64And, S(negative)]);
                self.ops(&[G(base[1]), K(0), I::I64LtS]);
                self.negate_if(base);
            }
            let result = self.power_loop(base, |body, a, b| body.product(a, b, wrapping));
            if signed && !wrapping {
                self.restore_sign(result, negative);
            }
            self.encode_words(&result, ty);
            return;
        }
        let base = if bits <= 32 {
            self.ops(&[
                G(0),
                K(32),
                if signed { I::I64ShrS } else { I::I64ShrU },
                S(0),
            ]);
            0
        } else {
            self.limb(0, ty, 0)
        };
        let [result] = self.power_loop([base], |body, [a], [b]| {
            let out = body.temp();
            body.ops(&[G(a), G(b), I::I64Mul, S(out)]);
            if !wrapping {
                if bits <= 32 {
                    body.check_small(out, bits, signed);
                } else {
                    body.check_product64(a, b, out, signed);
                }
            }
            [out]
        });
        if bits <= 32 {
            self.encode_small(result, ty);
        } else {
            self.encode_words(&[result], ty);
        }
    }

    // Exponentiation by squaring, sharing one multiplication site for
    // odd and even steps. The invariant is result * base^remaining. An
    // odd step consumes one factor. An even step squares the base and
    // halves the exponent. The final step never squares an unused base.
    fn power_loop<const N: usize>(
        &mut self,
        base: [u32; N],
        multiply: impl Fn(&mut Self, [u32; N], [u32; N]) -> [u32; N],
    ) -> [u32; N] {
        let result: [u32; N] = std::array::from_fn(|_| self.temp());
        let odd = self.temp();
        self.ops(&[
            K(1),
            S(result[0]),
            I::Block(Block::Empty),
            I::Loop(Block::Empty),
            G(1),
            I::I64Eqz,
            I::BrIf(1),
            G(1),
            K(1),
            I::I64And,
            S(odd),
        ]);
        let lhs = std::array::from_fn(|i| {
            let local = self.temp();
            self.ops(&[
                G(result[i]),
                G(base[i]),
                G(odd),
                I::I32WrapI64,
                I::Select,
                S(local),
            ]);
            local
        });
        let product = multiply(self, lhs, base);
        self.ops(&[G(odd), I::I32WrapI64, I::If(Block::Empty)]);
        for i in 0..N {
            self.ops(&[G(product[i]), S(result[i])]);
        }
        self.ops(&[G(1), K(1), I::I64Sub, S(1), I::Else]);
        for i in 0..N {
            self.ops(&[G(product[i]), S(base[i])]);
        }
        self.ops(&[
            G(1),
            K(1),
            I::I64ShrU,
            S(1),
            I::End,
            I::Br(0),
            I::End,
            I::End,
        ]);
        result
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/products.rs"]
mod tests;
