//! Integer logarithms with fixed bases. Unbox once for the domain
//! test and the calculation. Neither case allocates an output object.
use super::*;

impl Body<'_> {
    pub(super) fn checked_log(&mut self, ty: &Ty, decimal: bool) {
        let (width, signed) = ty.integer().unwrap();
        let lo = if width <= 32 {
            // Narrow primitives already have canonical 32-bit payloads.
            let n = self.temp();
            self.ops(&[
                G(0),
                K(32),
                if signed { I::I64ShrS } else { I::I64ShrU },
                S(n),
            ]);
            n
        } else {
            self.limb(0, ty, 0)
        };
        let high = if width == 128 {
            let hi = self.limb(0, ty, 1);
            self.ops(&[G(lo), G(hi), I::I64Or, I::I64Eqz]);
            if signed {
                self.ops(&[G(hi), K(0), I::I64LtS, I::I32Or]);
            }
            Some(hi)
        } else {
            if signed {
                self.ops(&[G(lo), K(0), I::I64LeS]);
            } else {
                self.ops(&[G(lo), I::I64Eqz]);
            }
            None
        };
        self.ops(&[I::If(Block::Result(I64)), K(2), I::Else]);
        if decimal && width <= 16 {
            // Only two or four thresholds can be reached.
            self.ops(&[G(lo), K(10), I::I64GeU]);
            for exponent in 2..=width / 4 {
                self.ops(&[G(lo), K(10i64.pow(exponent)), I::I64GeU, I::I32Add]);
            }
            self.ops(&[I::I64ExtendI32U]);
        } else {
            // Return bit length for decimal, or the top bit index for binary.
            let offset = i64::from(decimal);
            self.ops(&[K(63 + offset), G(lo), I::I64Clz, I::I64Sub]);
            if let Some(hi) = high {
                self.ops(&[
                    K(127 + offset),
                    G(hi),
                    I::I64Clz,
                    I::I64Sub,
                    G(hi),
                    I::I64Eqz,
                    I::Select,
                ]);
            }
            if decimal {
                self.decimal_log(lo, high, width);
            }
        }
        self.ops(&[K(32), I::I64Shl, K(4), I::I64Or, I::End]);
    }

    // For every bit length b in 1..=128, e = b*1233 >> 12 equals
    // floor(log10(2^b)). The ratio between adjacent powers of two is
    // smaller than ten, so only a comparison with 10^e is needed.
    fn decimal_log(&mut self, lo: u32, high: Option<u32>, width: u32) {
        let e = self.temp();
        self.ops(&[K(1233), I::I64Mul, K(12), I::I64ShrU, S(e)]);
        // If the high word is nonzero, 19 <= e <= 38. Factor out
        // 10^19 so both factors always fit a single unsigned limb.
        let digits = if let Some(hi) = high {
            let k = self.temp();
            self.ops(&[
                G(e),
                K(0),
                K(19),
                G(hi),
                I::I64Eqz,
                I::Select,
                I::I64Sub,
                S(k),
            ]);
            k
        } else {
            e
        };
        self.ops(&[G(e)]);
        let power = self.temp();
        let stages = if width == 32 { 4 } else { 5 };
        for i in 0..stages {
            let step = 1u32 << i;
            self.ops(&[
                K(10i64.pow(step)),
                K(1),
                G(digits),
                K(i64::from(step)),
                I::I64And,
                I::I32WrapI64,
                I::Select,
            ]);
            if i != 0 {
                self.ops(&[I::I64Mul]);
            }
        }
        self.ops(&[S(power)]);
        if let Some(hi) = high {
            self.ops(&[G(hi), I::I64Eqz, I::If(Block::Result(w::ValType::I32))]);
        }
        self.ops(&[G(lo), G(power), I::I64LtU]);
        if let Some(hi) = high {
            let scale = self.temp();
            self.ops(&[I::Else, K(10u64.pow(19) as i64), S(scale)]);
            let top = self.high_product(power, scale);
            // At equality of the high limbs the low product still
            // decides which side of the decimal boundary contains x.
            self.ops(&[
                G(hi),
                G(top),
                I::I64LtU,
                G(hi),
                G(top),
                I::I64Eq,
                G(lo),
                G(power),
                G(scale),
                I::I64Mul,
                I::I64LtU,
                I::I32And,
                I::I32Or,
                I::End,
            ]);
        }
        self.ops(&[I::I64ExtendI32U, I::I64Sub]);
    }
}
