//! Averages and absolute distances fit the destination even when the
//! intermediate sum or signed difference overflows the input type.
use super::*;

impl Body<'_> {
    pub(in crate::soroban::backend) fn distance(&mut self, ty: &Ty, midpoint: bool) {
        let (bits, signed) = ty.integer().unwrap();
        if bits <= 32 {
            let shr = if signed { I::I64ShrS } else { I::I64ShrU };
            self.ops(&[G(0), K(32), shr.clone(), G(1), K(32), shr]);
            if midpoint {
                self.ops(&[I::I64Add, K(2), I::I64DivS]);
            } else {
                let d = self.temp();
                self.ops(&[
                    I::I64Sub,
                    S(d),
                    K(0),
                    G(d),
                    I::I64Sub,
                    G(d),
                    G(d),
                    K(0),
                    I::I64LtS,
                    I::Select,
                ]);
            }
            let output = if midpoint { ty } else { &Ty::U32 };
            self.ops(&[K(32), I::I64Shl, K(output.tag().unwrap()), I::I64Or]);
            return;
        }
        let count = bits as usize / 64;
        let (mut a, mut b) = ([0; 2], [0; 2]);
        for (i, slot) in a.iter_mut().take(count).enumerate() {
            *slot = self.limb(0, ty, i);
        }
        for (i, slot) in b.iter_mut().take(count).enumerate() {
            *slot = self.limb(1, ty, i);
        }
        if midpoint {
            self.average(ty, a, b, count, signed);
        } else {
            self.difference(a, b, count, signed);
        }
    }

    // floor((a+b)/2) = (a & b) + ((a ^ b) >> 1). Shift the
    // XOR across the limb boundary and propagate a single carry.
    fn average(&mut self, ty: &Ty, a: [u32; 2], b: [u32; 2], count: usize, signed: bool) {
        let [low, high, common, delta] = std::array::from_fn(|_| self.temp());
        let shr = if signed { I::I64ShrS } else { I::I64ShrU };
        self.ops(&[
            G(a[0]),
            G(b[0]),
            I::I64And,
            I::LocalTee(common),
            G(a[0]),
            G(b[0]),
            I::I64Xor,
            I::LocalTee(delta),
            K(1),
        ]);
        if count == 1 {
            self.ops(&[shr, I::I64Add, S(low)]);
        } else {
            let top = self.temp();
            self.ops(&[
                I::I64ShrU,
                G(a[1]),
                G(b[1]),
                I::I64Xor,
                I::LocalTee(top),
                K(63),
                I::I64Shl,
                I::I64Or,
                I::I64Add,
                S(low),
                G(a[1]),
                G(b[1]),
                I::I64And,
                G(top),
                K(1),
                shr,
                I::I64Add,
                G(low),
                G(common),
                I::I64LtU,
                I::I64ExtendI32U,
                I::I64Add,
                S(high),
            ]);
        }
        if signed {
            // Rust rounds towards zero. Add exactly one to a negative
            // floor with odd sum, including carry through an all-ones low word.
            let top = if count == 1 { low } else { high };
            let fixed = self.temp();
            self.ops(&[
                G(low),
                G(top),
                K(63),
                I::I64ShrU,
                G(delta),
                I::I64And,
                I::I64Add,
                S(fixed),
            ]);
            if count == 2 {
                self.ops(&[
                    G(high),
                    G(fixed),
                    G(low),
                    I::I64LtU,
                    I::I64ExtendI32U,
                    I::I64Add,
                    S(high),
                ]);
            }
            self.encode_words(&[fixed, high], ty);
        } else {
            self.encode_words(&[low, high], ty);
        }
    }

    // Subtract in the unsigned ring. The direction depends on the
    // original signedness of the top limb, never on the wrapped result.
    fn difference(&mut self, a: [u32; 2], b: [u32; 2], count: usize, signed: bool) {
        let less = if signed { I::I64LtS } else { I::I64LtU };
        let low = self.temp();
        self.ops(&[G(a[0]), G(b[0]), I::I64Sub, S(low)]);
        if count == 1 {
            self.ops(&[
                K(0),
                G(low),
                I::I64Sub,
                G(low),
                G(a[0]),
                G(b[0]),
                less,
                I::Select,
            ]);
            self.invoke(Helper::Pack(Ty::U64));
        } else {
            let high = self.temp();
            self.ops(&[
                G(a[1]),
                G(b[1]),
                I::I64Sub,
                G(a[0]),
                G(b[0]),
                I::I64LtU,
                I::I64ExtendI32U,
                I::I64Sub,
                S(high),
                G(a[1]),
                G(b[1]),
                less,
                G(a[1]),
                G(b[1]),
                I::I64Eq,
                G(a[0]),
                G(b[0]),
                I::I64LtU,
                I::I32And,
                I::I32Or,
            ]);
            self.negate_if([low, high]);
            self.encode_words(&[low, high], &Ty::U128);
        }
    }
}
