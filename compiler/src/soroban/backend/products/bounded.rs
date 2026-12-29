//! Exact signed multiplication for two already bounded SDK I256 values.
//! Both magnitudes are at most 2^127, so the product fits even when both
//! inputs are endpoints. The ordinary unrestricted SDK operation is separate.
use super::*;

impl Body<'_> {
    // B = 2^64. Add one product to the current digit and optional carry.
    // Each wrapping low addition carries precisely when the result is
    // smaller than its addend. The updated high word cannot overflow:
    // (B - 1)^2 + 2(B - 1) = B^2 - 1.
    fn product_cell(&mut self, x: u32, y: u32, digit: u32, high: u32, carry: Option<u32>) {
        let sum = self.temp();
        self.ops(&[G(x), G(y)]);
        self.invoke(Helper::MulHigh);
        self.ops(&[G(x), G(y), I::I64Mul]);
        for addend in [Some(digit), carry].into_iter().flatten() {
            // Stack on both edges: high, low. Keep the original addend
            // available for the unsigned comparison until the final store.
            self.ops(&[
                G(addend),
                I::I64Add,
                I::LocalTee(sum),
                G(addend),
                I::I64LtU,
                I::I64ExtendI32U,
                I::I64Add,
                G(sum),
            ]);
        }
        self.ops(&[S(digit), S(high)]);
    }

    pub(in crate::soroban::backend) fn bounded_i256_product(&mut self) {
        debug_assert!(self.shared_limbs.is_none());
        let a = [self.limb(0, &Ty::I256, 0), self.limb(0, &Ty::I256, 1)];
        let b = [self.limb(1, &Ty::I256, 0), self.limb(1, &Ty::I256, 1)];
        let negative = self.temp();

        // If both second limbs vanish, both factors are nonnegative u64s.
        // Otherwise consult limb 3, never bit 127. In particular +2^127
        // and -2^127 have identical low halves and opposite signs.
        self.ops(&[
            G(a[1]),
            G(b[1]),
            I::I64Or,
            K(0),
            I::I64Ne,
            I::If(Block::Empty),
        ]);
        let left = self.limb(0, &Ty::I256, 3);
        let right = self.limb(1, &Ty::I256, 3);
        self.ops(&[G(left), G(right), I::I64Xor, S(negative)]);
        for (top, limbs) in [(left, a), (right, b)] {
            self.ops(&[G(top), K(0), I::I64LtS]);
            self.negate_if(limbs);
        }
        self.ops(&[I::End]);

        // Little-endian result. A fresh adapter frame starts with zero
        // locals for negative, z2 and z3 on paths that skip their writes.
        let z @ [z0, z1, z2, z3] = std::array::from_fn(|_| self.temp());
        self.ops(&[G(a[0]), G(b[0])]);
        self.invoke(Helper::MulHigh);
        self.ops(&[S(z1), G(a[0]), G(b[0]), I::I64Mul, S(z0)]);
        self.ops(&[
            G(a[1]),
            G(b[1]),
            I::I64Or,
            K(0),
            I::I64Ne,
            I::If(Block::Empty),
        ]);
        let carry = self.temp();
        self.product_cell(a[1], b[0], z1, z2, None);
        self.product_cell(a[0], b[1], z1, carry, None);
        self.product_cell(a[1], b[1], z2, z3, Some(carry));
        self.ops(&[I::End]);

        // Subtract the magnitude from zero, highest digit first. A lower
        // prefix borrows iff any bit of it is set. All its digits are
        // still original when consulted, including when the product is zero.
        self.ops(&[G(negative), K(0), I::I64LtS, I::If(Block::Empty)]);
        for i in (0..4).rev() {
            self.ops(&[K(0), G(z[i]), I::I64Sub]);
            if i > 0 {
                self.ops(&[G(z0)]);
                for &lower in &z[1..i] {
                    self.ops(&[G(lower), I::I64Or]);
                }
                self.ops(&[K(0), I::I64Ne, I::I64ExtendI32U, I::I64Sub]);
            }
            self.ops(&[S(z[i])]);
        }
        self.ops(&[I::End]);
        self.encode_words(&z, &Ty::I256);
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/product_words.rs"]
mod tests;
