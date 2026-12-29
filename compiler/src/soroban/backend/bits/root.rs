//! Signed callers have already rejected negative operands. A native
//! quotient suffices even for u128: find the normalized high root, then
//! finish the low digit with one division and at most one correction.
use super::*;
use I::LocalTee as T;

impl Body<'_> {
    pub(super) fn root(&mut self, words: &[u32], width: u32) -> u32 {
        let lo = words[0];
        if width <= 32 {
            return self.digit_root(lo, width);
        }
        if width == 64 {
            return self.native_root(lo);
        }
        let high = words[1];
        let shift = self.temp();
        let n = self.temp();
        // Normalize by an even count 2k. With a zero high limb this
        // count is 64 and the new high limb is exactly the old low limb.
        // A Wasm shift by 64 acts as zero, so explicitly suppress the
        // cross-limb contribution when the count itself is zero.
        self.ops(&[
            G(high),
            I::I64Clz,
            K(-2),
            I::I64And,
            S(shift),
            G(high),
            G(shift),
            I::I64Shl,
            K(0),
            G(lo),
            K(64),
            G(shift),
            I::I64Sub,
            I::I64ShrU,
            G(shift),
            I::I64Eqz,
            I::Select,
            I::I64Or,
            S(n),
        ]);
        let a = self.native_root(n);
        self.ops(&[G(shift), K(64), I::I64Ne, I::If(Block::Empty)]);
        self.low_digit(n, lo, shift, a);
        self.ops(&[I::End]);
        a
    }

    fn native_root(&mut self, n: u32) -> u32 {
        let s = self.temp();
        let q = self.temp();
        // Zero leaves the fresh local zero. Otherwise start with
        // 2^ceil(bit_length(n)/2), an upper bound at most 2^32.
        self.ops(&[
            I::Block(Block::Empty),
            G(n),
            I::I64Eqz,
            I::BrIf(0),
            K(1),
            K(32),
            G(n),
            I::I64Clz,
            K(1),
            I::I64ShrU,
            I::I64Sub,
            I::I64Shl,
            S(s),
            I::Loop(Block::Empty),
            G(n),
            G(s),
            I::I64DivU,
            T(q),
            G(s),
            I::I64GeU,
            I::BrIf(1),
            // For q < s, the average strictly decreases, fits in one
            // word and remains at least floor(sqrt(n)).
            G(s),
            G(q),
            I::I64Add,
            K(1),
            I::I64ShrU,
            S(s),
            I::Br(0),
            I::End,
            I::End,
        ]);
        s
    }

    fn low_digit(&mut self, high: u32, low: u32, shift: u32, a: u32) {
        // B=2^32. Normalization gives B/2 <= a < B. Since
        // 0 <= H-a² <= 2a, D=(H-a²)*B/2 + floor(L/(2B)) fits
        // in one unsigned word, and g=floor(D/a) <= B.
        let [l, d, g, r] = std::array::from_fn(|_| self.temp());
        self.ops(&[
            G(low),
            G(shift),
            I::I64Shl,
            S(l),
            G(high),
            G(a),
            G(a),
            I::I64Mul,
            I::I64Sub,
            K(31),
            I::I64Shl,
            G(l),
            K(33),
            I::I64ShrU,
            I::I64Or,
            T(d),
            G(a),
            I::I64DivU,
            S(g),
            G(d),
            G(a),
            I::I64RemU,
            S(r),
            // For t=aB+g the signed residual is 2Br + L%(2B) - g².
            // It is below 2t+1 and at least 1-2t, so the only possible
            // roots are t and t-1. The 65th bits of g² and 2Br are
            // g>>32 and r>>31. When g=B the latter is necessarily zero.
            G(a),
            K(32),
            I::I64Shl,
            G(g),
            I::I64Add,
            G(g),
            K(32),
            I::I64ShrU,
            I::I32WrapI64,
            G(r),
            K(31),
            I::I64ShrU,
            I::I64Eqz,
            G(g),
            G(g),
            I::I64Mul,
            G(r),
            K(33),
            I::I64Shl,
            G(l),
            K((1 << 33) - 1),
            I::I64And,
            I::I64Or,
            I::I64GtU,
            I::I32And,
            I::I32Or,
            I::I64ExtendI32U,
            // t can equal 2^64. Modular subtraction is exact *after*
            // the correction, before unscaling the result by k bits.
            I::I64Sub,
            G(shift),
            K(1),
            I::I64ShrU,
            I::I64ShrU,
            S(a),
        ]);
    }

    // The narrow digit recurrence needs no division or normalization.
    fn digit_root(&mut self, n: u32, width: u32) -> u32 {
        let [mask, result, test, square] = std::array::from_fn(|_| self.temp());
        self.ops(&[
            K(1i64 << (width / 2 - 1)),
            S(mask),
            I::Loop(Block::Empty),
            G(result),
            G(mask),
            I::I64Or,
            S(test),
            G(test),
            G(test),
            I::I64Mul,
            S(square),
            G(test),
            G(result),
            G(square),
            G(n),
            I::I64LeU,
            I::Select,
            S(result),
            G(mask),
            K(1),
            I::I64ShrU,
            T(mask),
            K(0),
            I::I64Ne,
            I::BrIf(0),
            I::End,
        ]);
        result
    }
}
