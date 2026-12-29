//! A shared, single-result Wasm divider for Rust's two-word integers.
//! Only the tagged operands and final result cross the host boundary.
use super::*;
use I::{I64Const as K, LocalGet as G, LocalSet as S};

const QUOTIENT: i64 = 0;
const REMAINDER: i64 = 1;
const EUCLIDEAN: i64 = 2;
const CHECKED: i64 = 4;

impl Body<'_> {
    pub(super) fn division128(&mut self, op: &str, ty: &Ty) {
        let mode = match op {
            "/" => QUOTIENT,
            "rem_euclid" if *ty == Ty::I128 => EUCLIDEAN,
            _ => REMAINDER,
        };
        let flags = mode | if self.optional { CHECKED } else { 0 };
        self.ops(&[G(0), G(1), K(flags)]);
        self.invoke(Helper::Div128(ty.clone()));
    }

    fn at_least(&mut self, [a, ah]: [u32; 2], [b, bh]: [u32; 2]) {
        self.ops(&[
            G(ah),
            G(bh),
            I::I64GtU,
            G(ah),
            G(bh),
            I::I64Eq,
            G(a),
            G(b),
            I::I64GeU,
            I::I32And,
            I::I32Or,
        ]);
    }

    fn subtract_pair(&mut self, [a, ah]: [u32; 2], [b, bh]: [u32; 2]) {
        // Read the borrow before overwriting the low word.
        self.ops(&[
            G(ah),
            G(bh),
            I::I64Sub,
            G(a),
            G(b),
            I::I64LtU,
            I::I64ExtendI32U,
            I::I64Sub,
            S(ah),
            G(a),
            G(b),
            I::I64Sub,
            S(a),
        ]);
    }

    // For 0 < D < 2^63, append as many dividend bits as fit above
    // the current remainder in a native word. W = min(clz(R), left)
    // is positive because R < D. It is below 64 on entry because
    // R != 0, and on later iterations because left has decreased.
    // Thus neither shift wraps, even if an intermediate R is zero.
    fn divide_digits(&mut self, q: u32, r: u32, d: u32, [left, width]: [u32; 2]) {
        self.ops(&[
            I::Loop(Block::Empty),
            G(r),
            G(r),
            I::I64Clz,
            I::LocalTee(width),
            G(left),
            G(width),
            G(left),
            I::I64LtU,
            I::Select,
            I::LocalTee(width),
            I::I64Shl,
            G(q),
            K(64),
            G(width),
            I::I64Sub,
            I::I64ShrU,
            I::I64Or,
            I::LocalTee(r),
            // The numerator is below D * 2^W. The quotient digit
            // therefore fits exactly in the W newly vacant positions.
            G(d),
            I::I64DivU,
            G(q),
            G(width),
            I::I64Shl,
            I::I64Or,
            S(q),
            G(r),
            G(d),
            I::I64RemU,
            S(r),
            G(left),
            G(width),
            I::I64Sub,
            I::LocalTee(left),
            I::I32WrapI64,
            I::BrIf(0),
            I::End,
        ]);
    }

    // Write one quotient bit per step, reusing the low dividend word for
    // the unprocessed suffix followed by the quotient bits already known.
    fn divide_bits(&mut self, q: u32, r: [u32; 2], d: [u32; 2], [left, width]: [u32; 2]) {
        // The high prefix R is a nonzero remainder. Its next bits
        // cannot contribute to the quotient until the prefix reaches
        // the bit length of D. Leave the first possible one for the
        // normal comparison. For equal bit lengths keep all 64 rounds.
        //
        // rounds = 65 + bits(R) - bits(D)
        //        = 1 + clz128(D) - clz64(R)
        // Here D >= 2^63 so clz128(D) = clz64(D.high) even when
        // D.high is zero. R >= D.high on this path (A >= D), hence at
        // least one round remains. Never shift a Wasm i64 by 64.
        self.ops(&[
            G(d[1]),
            I::I64Clz,
            G(r[0]),
            I::I64Clz,
            I::I64Sub,
            K(1),
            I::I64Add,
            I::LocalTee(width),
            G(left),
            I::I64LtU,
            I::If(Block::Empty),
            G(r[0]),
            G(width),
            I::LocalTee(left),
            I::I64ShrU,
            S(r[1]),
            G(r[0]),
            K(64),
            G(left),
            I::I64Sub,
            I::LocalTee(width),
            I::I64Shl,
            G(q),
            G(left),
            I::I64ShrU,
            I::I64Or,
            S(r[0]),
            G(q),
            G(width),
            I::I64Shl,
            S(q),
            I::End,
            I::Loop(Block::Empty),
        ]);
        // R is at most the prefix processed so far, which before each
        // shift has at most 127 bits. R < D means one subtraction suffices.
        for (dst, src) in [(r[1], r[0]), (r[0], q)] {
            self.ops(&[
                G(dst),
                K(1),
                I::I64Shl,
                G(src),
                K(63),
                I::I64ShrU,
                I::I64Or,
                S(dst),
            ]);
        }
        self.ops(&[G(q), K(1), I::I64Shl, S(q)]);
        self.at_least(r, d);
        self.ops(&[I::If(Block::Empty)]);
        self.subtract_pair(r, d);
        self.ops(&[
            G(q),
            K(1),
            I::I64Or,
            S(q),
            I::End,
            G(left),
            K(1),
            I::I64Sub,
            I::LocalTee(left),
            I::I32WrapI64,
            I::BrIf(0),
            I::End,
        ]);
    }

    pub(super) fn divide128(&mut self, ty: &Ty) {
        let signed = *ty == Ty::I128;
        let a = [self.limb(0, ty, 0), self.limb(0, ty, 1)];
        let b = [self.limb(1, ty, 0), self.limb(1, ty, 1)];
        self.ops(&[G(b[0]), G(b[1]), I::I64Or, I::I64Eqz]);
        if signed {
            // MIN / -1 and MIN % -1 both overflow under Rust rules.
            self.ops(&[
                G(a[1]),
                K(i64::MIN),
                I::I64Eq,
                G(a[0]),
                I::I64Eqz,
                I::I32And,
                G(b[0]),
                G(b[1]),
                I::I64And,
                K(-1),
                I::I64Eq,
                I::I32And,
                I::I32Or,
            ]);
        }
        self.ops(&[
            I::If(Block::Empty),
            G(2),
            K(CHECKED),
            I::I64GeU,
            I::If(Block::Empty),
            K(2),
            I::Return,
            I::End,
            I::Unreachable,
            I::End,
        ]);
        if signed {
            // Preserve both signs in the now-dead argument slots. The
            // absolute magnitude of MIN fits in an unsigned pair.
            for (slot, arg) in [(0, a), (1, b)] {
                self.ops(&[G(arg[1]), I::LocalTee(slot), K(0), I::I64LtS]);
                self.negate_if(arg);
            }
        }

        // Initially the high quotient and remainder limbs are both zero.
        let q = [a[0], self.temp()];
        let r = [a[1], self.temp()];
        let counters = [self.temp(), self.temp()];
        self.at_least(a, b);
        self.ops(&[
            I::If(Block::Empty),
            // Divide the high prefix first. If D itself has a high limb,
            // then the quotient here is zero and the remainder is H.
            G(b[1]),
            I::I64Eqz,
            I::If(Block::Empty),
            G(r[0]),
            G(b[0]),
            I::I64DivU,
            S(q[1]),
            G(r[0]),
            G(b[0]),
            I::I64RemU,
            S(r[0]),
            I::End,
            // With no carry, finish in native i64. A >= D implies
            // H >= D.high, so a zero carry already implies D.high = 0.
            G(r[0]),
            I::I64Eqz,
            I::If(Block::Empty),
            G(q[0]),
            G(b[0]),
            I::I64RemU,
            S(r[0]),
            G(q[0]),
            G(b[0]),
            I::I64DivU,
            S(q[0]),
            I::Else,
            K(64),
            S(counters[0]),
            G(b[1]),
            G(b[0]),
            K(63),
            I::I64ShrU,
            I::I64Or,
            I::I64Eqz,
            I::If(Block::Empty),
        ]);
        self.divide_digits(q[0], r[0], b[0], counters);
        self.ops(&[I::Else]);
        self.divide_bits(q[0], r, b, counters);
        self.ops(&[
            I::End,
            I::End,
            I::Else,
            // A < D. Move the original dividend before clearing Q.
            G(a[1]),
            S(r[1]),
            G(a[0]),
            S(r[0]),
            K(0),
            S(q[0]),
            I::End,
            G(2),
            K(3),
            I::I64And,
            I::LocalTee(2),
            I::I32WrapI64,
            I::If(Block::Empty),
        ]);
        if signed {
            // Remainder follows the dividend sign. For a negative dividend
            // with a non-zero Euclidean remainder, negate (R - D) below.
            self.ops(&[
                K(0),
                S(1),
                G(2),
                K(EUCLIDEAN),
                I::I64Eq,
                G(0),
                K(0),
                I::I64LtS,
                I::I32And,
                G(r[0]),
                G(r[1]),
                I::I64Or,
                K(0),
                I::I64Ne,
                I::I32And,
                I::If(Block::Empty),
            ]);
            self.subtract_pair(r, b);
            self.ops(&[I::End]);
        }
        self.ops(&[G(r[0]), S(q[0]), G(r[1]), S(q[1]), I::End]);
        if signed {
            self.ops(&[G(0), G(1), I::I64Xor, K(0), I::I64LtS]);
            self.negate_if(q);
        }
        self.encode_words(&q, ty);
    }
}
