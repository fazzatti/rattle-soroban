//! Fixed UTF-8 fields arrive low byte first. The status is four times
//! the valid prefix length plus the malformed length. The low two bits
//! are zero for both complete inputs and well-formed truncated suffixes.
use super::*;
use I::LocalTee as T;

impl Body<'_> {
    // The lead-dependent first continuation ranges are identical at
    // either width. Later continuations always use 80..=BF.
    fn first_low(&mut self, lead: u32) {
        self.ops(&[
            K(0xa0),
            K(0x90),
            K(0x80),
            G(lead),
            K(0xf0),
            I::I64Eq,
            I::Select,
            G(lead),
            K(0xe0),
            I::I64Eq,
            I::Select,
        ]);
    }

    fn first_high(&mut self, lead: u32) {
        self.ops(&[
            K(0x9f),
            K(0x8f),
            K(0xbf),
            G(lead),
            K(0xf4),
            I::I64Eq,
            I::Select,
            G(lead),
            K(0xed),
            I::I64Eq,
            I::Select,
        ]);
    }

    pub(super) fn utf8_prefix2(&mut self) {
        let pair = self.temp();
        let lead = self.temp();
        self.ops(&[
            G(0),
            K(32),
            I::I64ShrU,
            T(pair),
            K(0x8080),
            I::I64And,
            I::I64Eqz,
            I::If(Block::Result(I64)),
            K(8),
            I::Else,
            G(pair),
            K(255),
            I::I64And,
            S(lead),
            G(pair),
            K(8),
            I::I64ShrU,
            S(pair),
            G(lead),
            K(0x80),
            I::I64LtU,
            I::If(Block::Result(I64)),
            // One ASCII scalar followed by a non-ASCII byte. A valid
            // lead is truncated (4), everything else malformed (5).
            K(4),
            G(pair),
            K(0xc2),
            I::I64Sub,
            K(0xf4 - 0xc2),
            I::I64GtU,
            I::I64ExtendI32U,
            I::I64Add,
            I::Else,
            // On error only the first byte is consumed. A legal pair
            // completes a two-byte scalar (8) or needs more input (0).
            K(1),
            K(8),
            K(0),
            G(lead),
            K(0xe0),
            I::I64LtU,
            I::Select,
            G(lead),
            K(0xc2),
            I::I64Sub,
            K(0xf4 - 0xc2),
            I::I64GtU,
            G(pair),
        ]);
        self.first_low(lead);
        self.ops(&[I::I64LtU, I::I32Or, G(pair)]);
        self.first_high(lead);
        self.ops(&[
            I::I64GtU,
            I::I32Or,
            I::Select,
            I::End,
            I::End,
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
        ]);
    }

    pub(super) fn utf8_prefix4(&mut self) {
        // Wasm initializes the byte count, valid prefix and pending count
        // to zero. The limits are written before every multibyte sequence.
        let [data, i, good, pending, byte, low, high] = std::array::from_fn(|_| self.temp());
        self.ops(&[
            G(0),
            K(32),
            I::I64ShrU,
            T(data),
            K(0x8080_8080),
            I::I64And,
            I::I64Eqz,
            I::If(Block::Result(I64)),
            K(16),
            I::Else,
            I::Block(Block::Result(I64)),
            I::Loop(Block::Empty),
            G(data),
            K(0xff),
            I::I64And,
            S(byte),
            G(pending),
            I::I64Eqz,
            I::If(Block::Empty),
            G(byte),
            K(0x80),
            I::I64GeU,
            I::If(Block::Empty),
            // A non-ASCII lead must be in C2..=F4. Unsigned subtraction
            // rejects the lower interval too. A bad lead consumes one byte.
            G(byte),
            K(0xc2),
            I::I64Sub,
            K(0xf4 - 0xc2),
            I::I64GtU,
            I::If(Block::Empty),
            G(i),
            K(4),
            I::I64Mul,
            K(1),
            I::I64Add,
            I::Br(4),
            I::End,
            // One continuation for C/D, two for E and three for F.
            K(1),
            G(byte),
            K(4),
            I::I64ShrU,
            K(12),
            I::I64Sub,
            G(byte),
            K(0xe0),
            I::I64LtU,
            I::Select,
            S(pending),
        ]);
        self.first_low(byte);
        self.ops(&[S(low)]);
        self.first_high(byte);
        self.ops(&[
            S(high),
            I::End,
            I::Else,
            G(byte),
            G(low),
            I::I64LtU,
            G(byte),
            G(high),
            I::I64GtU,
            I::I32Or,
            I::If(Block::Empty),
            // A bad continuation starts the next chunk. The malformed
            // length is i - good, so the packed status is 3 * good + i.
            G(good),
            K(3),
            I::I64Mul,
            G(i),
            I::I64Add,
            I::Br(3),
            I::End,
            G(pending),
            K(1),
            I::I64Sub,
            S(pending),
            K(0x80),
            S(low),
            K(0xbf),
            S(high),
            I::End,
            G(data),
            K(8),
            I::I64ShrU,
            S(data),
            G(i),
            K(1),
            I::I64Add,
            T(i),
            G(good),
            G(pending),
            I::I64Eqz,
            I::Select,
            S(good),
            G(i),
            K(4),
            I::I64LtU,
            I::BrIf(0),
            I::End,
            // Exact completion and truncation have zero malformed length.
            G(good),
            K(4),
            I::I64Mul,
            I::End,
            I::End,
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
        ]);
    }
}
