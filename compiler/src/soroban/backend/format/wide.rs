//! Rust decimal formatting of primitive 64- and 128-bit integers. SDK
//! wrappers and raw Vals keep their distinct, representation-aware Debug.
use super::*;

impl Body<'_> {
    pub(super) fn render_wide(&mut self, ty: &Ty) {
        let (width, signed) = ty.integer().unwrap();
        // At most 20 bytes for i64::MIN/u64::MAX and 40 for i128::MIN.
        let words = if width == 64 { 3 } else { 5 };
        let end = self.imports.values(words) + 8 * words;
        let cursor = self.temp();
        self.ops(&[K(end as i64), S(cursor)]);
        if width == 64 {
            let value = self.limb(0, ty, 0);
            self.decimal(cursor, value, signed);
        } else {
            // Read each object limb once, high first as in SDK TryFromVal.
            // The same helpers sign-extend an immediate without imports.
            let hi = self.limb(0, ty, 1);
            let lo = self.limb(0, ty, 0);
            self.decimal128(cursor, hi, lo, signed);
        }
        self.render_slice(cursor, end);
    }

    fn decimal128(&mut self, cursor: u32, hi: u32, lo: u32, signed: bool) {
        let negative = self.temp();
        if signed {
            // Form the unsigned magnitude, including the asymmetric minimum.
            // Subtracting a nonzero low word borrows from the high word.
            self.ops(&[
                G(hi),
                K(0),
                I::I64LtS,
                I::I64ExtendI32U,
                T(negative),
                I::I32WrapI64,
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
        // Divide the high 64 bits followed by two 32-bit limbs by ten.
        // Each carried remainder is < 10 so each intermediate fits in u64.
        let middle = self.temp();
        let bottom = self.temp();
        self.ops(&[
            I::Block(Block::Empty),
            I::Loop(Block::Empty),
            G(hi),
            I::I64Eqz,
            I::BrIf(1),
            G(hi),
            K(10),
            I::I64RemU,
            K(32),
            I::I64Shl,
            G(lo),
            K(32),
            I::I64ShrU,
            I::I64Or,
            S(middle),
            G(middle),
            K(10),
            I::I64RemU,
            K(32),
            I::I64Shl,
            G(lo),
            K(u32::MAX.into()),
            I::I64And,
            I::I64Or,
            S(bottom),
            G(hi),
            K(10),
            I::I64DivU,
            S(hi),
            G(middle),
            K(10),
            I::I64DivU,
            K(32),
            I::I64Shl,
            G(bottom),
            K(10),
            I::I64DivU,
            I::I64Or,
            S(lo),
        ]);
        self.prepend(cursor, 1);
        self.ops(&[
            G(bottom),
            K(10),
            I::I64RemU,
            K(b'0'.into()),
            I::I64Add,
            I::I64Store8(at(0)),
            I::Br(0),
            I::End,
            I::End,
        ]);
        self.decimal(cursor, lo, false);
        if signed {
            self.ops(&[G(negative), I::I32WrapI64, I::If(Block::Empty)]);
            self.punctuation(cursor, b'-');
            self.ops(&[I::End]);
        }
    }
}
