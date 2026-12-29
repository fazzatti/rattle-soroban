//! Scalar formatting after the iterator has selected the escape form.
//! All operands are U32Vals. Neither operation reads guest memory.
use super::*;
use I::LocalTee as T;

impl Body<'_> {
    pub(super) fn unicode_width(&mut self) {
        // Four punctuation characters plus one to six hex digits.
        // CLZ on the tagged word counts high zeros in its u32 payload.
        // Force its low bit for zero and cap the number of digits at six.
        let leading = self.temp();
        self.ops(&[
            K(12),
            G(0),
            K(1 << 32),
            I::I64Or,
            I::I64Clz,
            K(2),
            I::I64ShrU,
            T(leading),
            K(2),
            G(leading),
            K(2),
            I::I64GtU,
            I::Select,
            I::I64Sub,
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
        ]);
    }

    pub(super) fn escape_at(&mut self) {
        let i = self.temp();
        let n = self.temp();
        let digit = self.temp();
        // Width 1 returns the scalar. Width 2 uses the selected short
        // escape. Otherwise every width includes the same \u{...} frame.
        self.ops(&[
            G(2),
            K(32),
            I::I64ShrU,
            T(n),
            K(1),
            I::I64Eq,
            I::If(Block::Result(I64)),
            G(0),
            K(32),
            I::I64ShrU,
            I::Else,
            G(1),
            K(32),
            I::I64ShrU,
            T(i),
            I::I64Eqz,
            I::If(Block::Result(I64)),
            K(92),
            I::Else,
            G(n),
            K(2),
            I::I64Eq,
            I::If(Block::Result(I64)),
            G(3),
            K(32),
            I::I64ShrU,
            I::Else,
            G(i),
            K(3),
            I::I64LtU,
            I::If(Block::Result(I64)),
            K(117),
            K(123),
            G(i),
            K(1),
            I::I64Eq,
            I::Select,
            I::Else,
            G(n),
            K(1),
            I::I64Sub,
            G(i),
            I::I64Eq,
            I::If(Block::Result(I64)),
            K(125),
            I::Else,
            // Rightmost digit is at n - 2. Retain the u32 shift mask.
            G(0),
            K(32),
            I::I64ShrU,
            G(n),
            K(2),
            I::I64Sub,
            G(i),
            I::I64Sub,
            K(7),
            I::I64And,
            K(2),
            I::I64Shl,
            I::I64ShrU,
            K(15),
            I::I64And,
            T(digit),
            K(48),
            K(87),
            G(digit),
            K(10),
            I::I64LtU,
            I::Select,
            I::I64Add,
            I::End,
            I::End,
            I::End,
            I::End,
            I::End,
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
        ]);
    }
}
