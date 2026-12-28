//! Fixed-width integer operations on unboxed limbs. Byte arrays cross
//! the host boundary in a single copy, using the record scratch area.
mod ascii;
mod escape;
mod logarithm;
mod root;
mod utf8;
use super::{adapters::u32val, *};
use I::{I32Const as P, I64Const as K, LocalGet as G, LocalSet as S};

const MEMORY: w::MemArg = w::MemArg {
    offset: 0,
    align: 2,
    memory_index: 0,
};

impl Body<'_> {
    pub(super) fn bits(&mut self, op: &BitOp, input: &Ty, output: &Ty) {
        if let BitOp::Rotate { left } = op {
            return self.rotate(input, *left);
        }
        if let BitOp::Ascii(kind) = op {
            self.ascii(*kind);
            return;
        }
        if *op == BitOp::UnicodeWidth {
            self.unicode_width();
            return;
        }
        if *op == BitOp::EscapeAt {
            self.escape_at();
            return;
        }
        if let BitOp::Sign { nonnegative } = op {
            // A low limb can never change the sign of an i128.
            let part = usize::from(*input == Ty::I128);
            let helper = Helper::Word(input.clone(), part);
            if self.imports.hosts.contains(&"obj_cmp") {
                // A small word already has the correct sign. obj_cmp
                // needs at least one object and a tagged numeric zero.
                self.ops(&[
                    G(0),
                    K(64),
                    I::I64And,
                    I::I64Eqz,
                    I::If(Block::Result(I64)),
                    G(0),
                    I::Else,
                    G(0),
                    K(input.tag().unwrap()),
                ]);
                self.host("obj_cmp");
                self.ops(&[I::End]);
            } else if self.layout.helpers.contains(&helper) {
                self.ops(&[G(0)]);
                self.invoke(helper);
            } else {
                self.unpack_word(input, part);
            }
            self.ops(&[
                K(0),
                if *nonnegative { I::I64GeS } else { I::I64LtS },
                I::I64ExtendI32U,
            ]);
            return;
        }
        if *op == BitOp::Utf8Prefix {
            if *input == Ty::U16 {
                self.utf8_prefix2();
            } else {
                debug_assert_eq!(*input, Ty::U32);
                self.utf8_prefix4();
            }
            return;
        }
        if let BitOp::CheckedLog { decimal } = op {
            self.checked_log(input, *decimal);
            return;
        }
        if *op == BitOp::Log {
            self.logarithm(input);
            return;
        }
        let decode = *op == BitOp::DecodeLe;
        let ty = if decode { output } else { input };
        let width = ty.integer().unwrap().0;
        let count = width.div_ceil(64) as usize;
        let size = (width / 8) as usize;
        let mut words = Vec::with_capacity(count);
        if decode {
            let address = self.imports.values(count);
            self.ops(&[G(0), K(u32val(0)), K(u32val(address)), K(u32val(size))]);
            self.host("bytes_copy_to_linear_memory");
            self.ops(&[I::Drop]);
            for i in 0..count {
                let local = self.temp();
                let load = match width {
                    8 => I::I64Load8U(w::MemArg { align: 0, ..MEMORY }),
                    16 => I::I64Load16U(w::MemArg { align: 1, ..MEMORY }),
                    32 => I::I64Load32U(MEMORY),
                    _ => I::I64Load(MEMORY),
                };
                self.ops(&[P((address + i * 8) as i32), load, S(local)]);
                words.push(local);
            }
        } else if width <= 32 {
            let local = self.temp();
            self.ops(&[G(0), K(32), I::I64ShrU]);
            if width < 32 {
                self.ops(&[K((1i64 << width) - 1), I::I64And]);
            }
            self.ops(&[S(local)]);
            words.push(local);
        } else {
            for i in 0..count {
                words.push(self.limb(0, ty, i));
            }
        }
        match op {
            BitOp::EncodeLe => {
                let address = self.imports.values(count);
                for (i, &local) in words.iter().enumerate() {
                    let store = if width <= 32 {
                        I::I64Store32(MEMORY)
                    } else {
                        I::I64Store(MEMORY)
                    };
                    self.ops(&[P((address + i * 8) as i32), G(local), store]);
                }
                self.ops(&[K(u32val(address)), K(u32val(size))]);
                self.host("bytes_new_from_linear_memory");
                return;
            }
            BitOp::Population | BitOp::Leading | BitOp::Trailing => {
                match words.as_slice() {
                    [lo] if width <= 32 => {
                        let ins = match op {
                            BitOp::Population => I::I32Popcnt,
                            BitOp::Leading => I::I32Clz,
                            _ => I::I32Ctz,
                        };
                        self.ops(&[G(*lo), I::I32WrapI64]);
                        // Clamp ctz(0) with a sentinel just above the
                        // source width. Leading zeroes include high padding.
                        if width < 32 && *op == BitOp::Trailing {
                            self.ops(&[P(1 << width), I::I32Or]);
                        }
                        self.ops(&[ins, I::I64ExtendI32U]);
                        if width < 32 && *op == BitOp::Leading {
                            self.ops(&[K(i64::from(32 - width)), I::I64Sub]);
                        }
                    }
                    [lo] => {
                        let ins = match op {
                            BitOp::Population => I::I64Popcnt,
                            BitOp::Leading => I::I64Clz,
                            _ => I::I64Ctz,
                        };
                        self.ops(&[G(*lo), ins]);
                    }
                    _ if *op == BitOp::Population => {
                        self.ops(&[
                            G(words[0]),
                            I::I64Popcnt,
                            G(words[1]),
                            I::I64Popcnt,
                            I::I64Add,
                        ]);
                    }
                    _ => {
                        let leading = *op == BitOp::Leading;
                        let count = || if leading { I::I64Clz } else { I::I64Ctz };
                        let (a, b) = if leading {
                            (words[1], words[0])
                        } else {
                            (words[0], words[1])
                        };
                        self.ops(&[
                            G(b),
                            count(),
                            K(64),
                            I::I64Add,
                            G(a),
                            count(),
                            G(a),
                            I::I64Eqz,
                            I::Select,
                        ]);
                    }
                }
                self.ops(&[K(32), I::I64Shl, K(4), I::I64Or]);
                return;
            }
            BitOp::SwapBytes | BitOp::ReverseBits => {
                words.reverse();
                for &word in &words {
                    let first = if *op == BitOp::SwapBytes { 3 } else { 0 };
                    for i in first..width.min(64).ilog2() {
                        let shift = 1u32 << i;
                        let low = u64::MAX / ((1u64 << shift) + 1);
                        let mask = if width <= 32 {
                            low & ((1u64 << width) - 1)
                        } else {
                            low
                        };
                        self.ops(&[
                            G(word),
                            K(mask as i64),
                            I::I64And,
                            K(shift.into()),
                            I::I64Shl,
                            G(word),
                            K(shift.into()),
                            I::I64ShrU,
                            K(mask as i64),
                            I::I64And,
                            I::I64Or,
                            S(word),
                        ]);
                    }
                }
            }
            BitOp::Root => {
                let root = self.root(&words, width);
                if width == 64 {
                    // Even sqrt(u64::MAX) fits a positive small payload.
                    self.ops(&[G(root), K(8), I::I64Shl, K(ty.tag().unwrap()), I::I64Or]);
                    return;
                }
                words[0] = root;
                if width == 128 {
                    words[1] = self.temp(); // root fits in one unsigned limb
                }
            }
            _ => {}
        }
        if width <= 32 {
            self.encode_small(words[0], ty);
        } else {
            self.encode_words(&words, ty);
        }
    }
}

impl Body<'_> {
    // Push (hi:lo) <= (bound_hi:bound_lo), comparing unsigned limbs.
    fn at_most(&mut self, lo: u32, hi: u32, bound_lo: u32, bound_hi: u32) {
        self.ops(&[
            G(hi),
            G(bound_hi),
            I::I64LtU,
            G(hi),
            G(bound_hi),
            I::I64Eq,
            G(lo),
            G(bound_lo),
            I::I64LeU,
            I::I32And,
            I::I32Or,
        ]);
    }

    // x and base have passed the Rust domain checks. Use word division
    // when possible. For 128-bit inputs, compare successive full powers
    // without allocating host objects for the intermediate products.
    fn logarithm(&mut self, ty: &Ty) {
        let count = self.temp();
        let [n, nh, ..] = self.words(0, ty);
        let [b, bh, ..] = self.words(1, ty);
        if ty.integer().unwrap().0 < 128 {
            self.ops(&[
                I::Block(Block::Empty),
                I::Loop(Block::Empty),
                G(n),
                G(b),
                I::I64LtU,
                I::BrIf(1),
                G(n),
                G(b),
                I::I64DivU,
                S(n),
                G(count),
                K(1),
                I::I64Add,
                S(count),
                I::Br(0),
                I::End,
                I::End,
            ]);
        } else {
            self.ops(&[G(bh), K(0), I::I64Ne, I::If(Block::Empty)]);
            // b >= 2^64 implies b^2 exceeds every u128.
            self.at_most(b, bh, n, nh);
            self.ops(&[I::I64ExtendI32U, S(count), I::Else]);
            // For the remaining bases 2 <= b < 2^64. Compute the
            // largest safe high limb once. The low product's carry
            // can still overflow the sum, checked separately below.
            let [lo, hi, cross, limit] = std::array::from_fn(|_| self.temp());
            self.ops(&[
                K(-1),
                G(b),
                I::I64DivU,
                S(limit),
                K(1),
                S(lo),
                I::Block(Block::Empty),
                I::Loop(Block::Empty),
                G(hi),
                G(limit),
                I::I64GtU,
                I::BrIf(1),
            ]);
            let carry = self.high_product(lo, b);
            self.ops(&[
                G(hi),
                G(b),
                I::I64Mul,
                I::LocalTee(cross),
                G(carry),
                I::I64Add,
                I::LocalTee(hi),
                G(cross),
                I::I64LtU,
                I::BrIf(1),
                G(lo),
                G(b),
                I::I64Mul,
                S(lo),
            ]);
            self.at_most(lo, hi, n, nh);
            self.ops(&[
                I::I32Eqz,
                I::BrIf(1),
                G(count),
                K(1),
                I::I64Add,
                S(count),
                I::Br(0),
                I::End,
                I::End,
                I::End,
            ]);
        }
        self.ops(&[G(count), K(32), I::I64Shl, K(4), I::I64Or]);
    }
}
