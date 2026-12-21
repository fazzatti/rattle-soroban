//! Execute primitive arithmetic on unboxed Wasm words. The small-value
//! representation has a 56-bit payload. Larger values use host objects.
use super::{integers::accessors, *};
use I::{I64Const as K, LocalGet as G, LocalSet as S};

impl Body<'_> {
    pub(super) fn unpack_word(&mut self, ty: &Ty, part: usize) {
        let signed = ty.integer().unwrap().1;
        self.ops(&[
            G(0),
            K(255),
            I::I64And,
            K(ty.tag().unwrap()),
            I::I64Eq,
            I::If(Block::Result(I64)),
        ]);
        if part == 0 {
            self.ops(&[G(0), K(8), if signed { I::I64ShrS } else { I::I64ShrU }]);
        } else {
            self.sign(0, signed);
        }
        self.ops(&[I::Else, G(0)]);
        self.host(accessors(ty).unwrap().1[part]);
        self.ops(&[I::End]);
    }

    pub(super) fn pack_words(&mut self, ty: &Ty) {
        let (bits, signed) = ty.integer().unwrap();
        // A small signed number must survive an arithmetic round trip and
        // its higher limbs must be a sign extension of the low limb.
        self.ops(&[
            G(0),
            K(8),
            I::I64Shl,
            K(8),
            if signed { I::I64ShrS } else { I::I64ShrU },
            G(0),
            I::I64Eq,
        ]);
        for high in 1..bits / 64 {
            self.sign(0, signed);
            self.ops(&[G(high), I::I64Eq, I::I32And]);
        }
        self.ops(&[
            I::If(Block::Result(I64)),
            G(0),
            K(8),
            I::I64Shl,
            K(ty.tag().unwrap()),
            I::I64Or,
            I::Else,
        ]);
        for i in (0..bits / 64).rev() {
            self.ops(&[G(i)]);
        }
        self.host(accessors(ty).unwrap().0);
        self.ops(&[I::End]);
    }

    pub(super) fn encode_words(&mut self, words: &[u32], ty: &Ty) {
        let f = Helper::Pack(ty.clone());
        for &word in &words[..f.argc()] {
            self.ops(&[G(word)]);
        }
        self.invoke(f);
    }

    pub(super) fn limb(&mut self, id: u32, ty: &Ty, part: usize) -> u32 {
        let out = self.temp();
        self.ops(&[G(id)]);
        self.invoke(Helper::Word(ty.clone(), part));
        self.ops(&[S(out)]);
        out
    }

    pub(super) fn word64(&mut self, op: &str, ty: &Ty, signed: bool, wrapping: bool) {
        let a = self.limb(0, ty, 0);
        let b = if matches!(op, "<<" | ">>") {
            self.ops(&[G(1), K(32), I::I64ShrU, I::LocalTee(1), K(64), I::I64GeU]);
            self.trap_if();
            1
        } else {
            self.limb(1, ty, 0)
        };
        if matches!(op, "/" | "%" | "rem_euclid") {
            self.ops(&[G(b), I::I64Eqz]);
            self.trap_if();
            if signed {
                self.reject_min_negative_one(a, b);
            }
        }
        let result = self.temp();
        self.ops(&[
            G(a),
            G(b),
            match op {
                "+" => I::I64Add,
                "-" => I::I64Sub,
                "*" => I::I64Mul,
                "/" if signed => I::I64DivS,
                "/" => I::I64DivU,
                "%" | "rem_euclid" if signed => I::I64RemS,
                "%" | "rem_euclid" => I::I64RemU,
                "<<" => I::I64Shl,
                ">>" if signed => I::I64ShrS,
                ">>" => I::I64ShrU,
                "&" => I::I64And,
                "|" => I::I64Or,
                _ => I::I64Xor,
            },
            S(result),
        ]);
        if !wrapping && matches!(op, "+" | "-") {
            self.check_sum(a, b, result, op == "-", signed);
        }
        if !wrapping && op == "*" {
            self.check_product64(a, b, result, signed);
        }
        if signed && op == "rem_euclid" {
            self.positive_remainder(result, b);
        }
        self.encode_words(&[result], ty)
    }

    pub(super) fn check_product64(&mut self, a: u32, b: u32, result: u32, signed: bool) {
        // For nonzero b the product is exact iff dividing it by b
        // recovers a. Guard Wasm's sole signed division overflow first.
        self.ops(&[G(b), K(0), I::I64Ne, I::If(Block::Empty)]);
        if signed {
            self.reject_min_negative_one(result, b);
        }
        self.ops(&[
            G(result),
            G(b),
            if signed { I::I64DivS } else { I::I64DivU },
            G(a),
            I::I64Ne,
        ]);
        self.trap_if();
        self.ops(&[I::End]);
    }

    fn reject_min_negative_one(&mut self, a: u32, b: u32) {
        self.ops(&[
            G(a),
            K(i64::MIN),
            I::I64Eq,
            G(b),
            K(-1),
            I::I64Eq,
            I::I32And,
        ]);
        self.trap_if();
    }

    // Sign overflow of a +/- b can be read from the top bit of each operand
    // and result. This works for one word or the top limb after carry/borrow.
    fn check_sum(&mut self, a: u32, b: u32, out: u32, subtract: bool, signed: bool) {
        if signed {
            self.ops(&[
                G(a),
                G(out),
                I::I64Xor,
                G(b),
                G(if subtract { a } else { out }),
                I::I64Xor,
                I::I64And,
                K(0),
                I::I64LtS,
            ]);
        } else {
            self.ops(&[G(out), G(a), if subtract { I::I64GtU } else { I::I64LtU }]);
        }
        self.trap_if();
    }

    pub(super) fn positive_remainder(&mut self, result: u32, b: u32) {
        self.ops(&[
            G(result),
            K(0),
            I::I64LtS,
            I::If(Block::Empty),
            G(result),
            G(b),
            K(0),
            G(b),
            I::I64Sub,
            G(b),
            K(0),
            I::I64GtS,
            I::Select,
            I::I64Add,
            S(result),
            I::End,
        ]);
    }
}

impl Body<'_> {
    pub(super) fn word128(&mut self, op: &str, ty: &Ty, signed: bool, wrapping: bool) {
        let a = self.limb(0, ty, 0);
        let ah = self.limb(0, ty, 1);
        let low = self.temp();
        let high = self.temp();
        if matches!(op, "<<" | ">>") {
            self.shift128([a, ah], [low, high], op == "<<", signed);
        } else {
            let b = self.limb(1, ty, 0);
            let bh = self.limb(1, ty, 1);
            let instruction = match op {
                "+" => I::I64Add,
                "-" => I::I64Sub,
                "&" => I::I64And,
                "|" => I::I64Or,
                _ => I::I64Xor,
            };
            self.ops(&[
                G(a),
                G(b),
                instruction.clone(),
                S(low),
                G(ah),
                G(bh),
                instruction.clone(),
            ]);
            if matches!(op, "+" | "-") {
                let subtract = op == "-";
                let carry = if subtract { I::I64GtU } else { I::I64LtU };
                // With wrapping unsigned words, a carry makes the low limb
                // smaller than a, a borrow makes it greater.
                self.ops(&[
                    G(low),
                    G(a),
                    carry.clone(),
                    I::I64ExtendI32U,
                    instruction,
                    S(high),
                ]);
                if !wrapping {
                    if signed {
                        self.check_sum(ah, bh, high, subtract, true);
                    } else {
                        // Compare the full result against the left operand.
                        // Carry into an all-ones limb can leave high == ah.
                        self.ops(&[
                            G(high),
                            G(ah),
                            carry.clone(),
                            G(high),
                            G(ah),
                            I::I64Eq,
                            G(low),
                            G(a),
                            carry,
                            I::I32And,
                            I::I32Or,
                        ]);
                        self.trap_if();
                    }
                }
            } else {
                self.ops(&[S(high)]);
            }
        }
        self.encode_words(&[low, high], ty);
    }

    fn shift128(&mut self, [a, ah]: [u32; 2], [low, high]: [u32; 2], left: bool, signed: bool) {
        let shr = if signed { I::I64ShrS } else { I::I64ShrU };
        self.ops(&[G(1), K(32), I::I64ShrU, I::LocalTee(1), K(128), I::I64GeU]);
        self.trap_if();
        self.ops(&[G(1), K(64), I::I64GeU, I::If(Block::Empty)]);
        // Wasm masks shift distances modulo 64. For 64..127 the live limb
        // crosses the boundary and the other is zero or sign extension.
        if left {
            self.ops(&[G(a), G(1), I::I64Shl, S(high)]);
        } else {
            self.ops(&[G(ah), G(1), shr.clone(), S(low)]);
            self.sign(ah, signed);
            self.ops(&[S(high)]);
        }
        self.ops(&[I::Else]);
        // Shift the carry by 1 and then 63-distance. A single shift by 64
        // would incorrectly contribute the entire other limb at distance 0.
        if left {
            self.ops(&[
                G(a),
                G(1),
                I::I64Shl,
                S(low),
                G(ah),
                G(1),
                I::I64Shl,
                G(a),
                K(1),
                I::I64ShrU,
                K(63),
                G(1),
                I::I64Sub,
                I::I64ShrU,
                I::I64Or,
                S(high),
            ]);
        } else {
            self.ops(&[
                G(ah),
                G(1),
                shr,
                S(high),
                G(a),
                G(1),
                I::I64ShrU,
                G(ah),
                K(1),
                I::I64Shl,
                K(63),
                G(1),
                I::I64Sub,
                I::I64Shl,
                I::I64Or,
                S(low),
            ]);
        }
        self.ops(&[I::End]);
    }
}
