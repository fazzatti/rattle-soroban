//! The low word and a Boolean carry or borrow from frozen unsigned inputs.
//! Only the final low word may need a numeric object.
use super::*;

impl Body<'_> {
    pub(in crate::soroban::backend) fn carry_sum(
        &mut self,
        ty: &Ty,
        subtract: bool,
        part: CarryPart,
    ) {
        let width = ty.integer().unwrap().0;
        let op = if subtract { I::I64Sub } else { I::I64Add };
        if width <= 32 {
            // The exact sum lies in [0, 2^(w+1)-1], and the difference
            // in [-2^w, 2^w-1]. Bit w gives the flag in both cases.
            let total = self.temp();
            self.ops(&[
                G(0),
                K(32),
                I::I64ShrU,
                G(1),
                K(32),
                I::I64ShrU,
                op.clone(),
                G(2),
                op,
                S(total),
            ]);
            if part != CarryPart::High {
                self.encode_small(total, ty);
            }
            if part != CarryPart::Low {
                self.ops(&[G(total), K(i64::from(width)), I::I64ShrU, K(1), I::I64And]);
            }
        } else {
            // Preserve the operand order of the first wrapping operation,
            // including all accessors when only the flag is selected.
            let n = (width / 64) as usize;
            let x: Vec<_> = (0..n).map(|i| self.limb(0, ty, i)).collect();
            let y: Vec<_> = (0..n).map(|i| self.limb(1, ty, i)).collect();
            let mut words = Vec::with_capacity(n);
            let mut bit = 2;
            for (i, (a, b)) in x.into_iter().zip(y).enumerate() {
                let out = self.temp();
                self.ops(&[G(a), G(b), op.clone(), G(bit), op.clone(), S(out)]);
                words.push(out);
                if i + 1 != n || part != CarryPart::Low {
                    // Equality also crosses the endpoint when b=MAX and
                    // the incoming bit is set. This applies at each limb.
                    let next = self.temp();
                    self.ops(&[
                        G(out),
                        G(a),
                        if subtract { I::I64GtU } else { I::I64LtU },
                        G(out),
                        G(a),
                        I::I64Eq,
                        G(bit),
                        I::I32WrapI64,
                        I::I32And,
                        I::I32Or,
                        I::I64ExtendI32U,
                        S(next),
                    ]);
                    bit = next;
                }
            }
            if part != CarryPart::High {
                self.encode_words(&words, ty);
            }
            if part != CarryPart::Low {
                self.ops(&[G(bit)]);
            }
        }
        if part == CarryPart::Pair {
            self.invoke(Helper::Vector(2));
        }
    }
}
