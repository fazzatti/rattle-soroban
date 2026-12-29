//! Unsigned carrying multiplication in Wasm words. There is no SDK object
//! for the double-width intermediate, even when the inputs are u128.
use super::*;

impl Body<'_> {
    // Little-endian limbs. Decode each object exactly once per projection.
    fn carry_digits(&mut self, input: u32, ty: &Ty) -> Vec<u32> {
        (0..ty.integer().unwrap().0 / 64)
            .map(|i| self.limb(input, ty, i as usize))
            .collect()
    }

    pub(in crate::soroban::backend) fn carry_product(&mut self, ty: &Ty, part: CarryPart) {
        let width = ty.integer().unwrap().0;
        if width <= 32 {
            // Even for u32 the largest possible result is 2^64 - 1.
            let total = self.temp();
            self.ops(&[
                G(0),
                K(32),
                I::I64ShrU,
                G(1),
                K(32),
                I::I64ShrU,
                I::I64Mul,
                G(2),
                K(32),
                I::I64ShrU,
                I::I64Add,
                G(3),
                K(32),
                I::I64ShrU,
                I::I64Add,
                S(total),
            ]);
            if part != CarryPart::High {
                self.encode_small(total, ty);
            }
            if part != CarryPart::Low {
                self.ops(&[G(total), K(i64::from(width)), I::I64ShrU, S(total)]);
                self.encode_small(total, ty);
            }
        } else {
            let a = self.carry_digits(0, ty);
            let b = self.carry_digits(1, ty);
            let mut result = self.carry_digits(2, ty);
            let extra = self.carry_digits(3, ty);
            let sum = self.temp();
            // Start at c. Row i adds (a[i] * b + d[i]) << (64*i).
            // Every cell fits two i64s since for B=2^64 we have
            // (B-1)^2 + (B-1) + (B-1) = B^2-1. Carry fits one digit.
            // For a low projection the upper digits can be omitted:
            // no later row will propagate carry toward a lower index.
            for (i, (&x, carry)) in a.iter().zip(extra).enumerate() {
                for (j, (&y, &digit)) in b.iter().zip(&result[i..]).enumerate() {
                    if part == CarryPart::Low && i + j + 1 == a.len() {
                        self.ops(&[
                            G(x),
                            G(y),
                            I::I64Mul,
                            G(digit),
                            I::I64Add,
                            G(carry),
                            I::I64Add,
                            S(digit),
                        ]);
                        break;
                    }
                    // Share the upper product. Each low-limb addition
                    // contributes one carry iff its result is smaller
                    // than the original addend. Read both before reuse.
                    self.ops(&[G(x), G(y)]);
                    self.invoke(Helper::MulHigh);
                    self.ops(&[
                        G(x),
                        G(y),
                        I::I64Mul,
                        G(digit),
                        I::I64Add,
                        I::LocalTee(sum),
                        G(digit),
                        I::I64LtU,
                        I::I64ExtendI32U,
                        I::I64Add,
                        G(sum),
                        G(carry),
                        I::I64Add,
                        I::LocalTee(digit),
                        G(carry),
                        I::I64LtU,
                        I::I64ExtendI32U,
                        I::I64Add,
                        S(carry),
                    ]);
                }
                if part != CarryPart::Low {
                    result.push(carry);
                }
            }
            if part != CarryPart::High {
                self.encode_words(&result[..a.len()], ty);
            }
            if part != CarryPart::Low {
                self.encode_words(&result[a.len()..], ty);
            }
        }
        if part == CarryPart::Pair {
            self.invoke(Helper::Vector(2));
        }
    }
}
