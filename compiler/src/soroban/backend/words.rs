//! Execute primitive arithmetic on unboxed Wasm words. The small-value
//! representation has a 56-bit payload. Larger values use host objects.
mod carry;
mod distances;
use super::{integers::accessors, *};
use I::{I64Const as K, LocalGet as G, LocalSet as S};

impl Body<'_> {
    // Both operands have already passed their SDK checks. Bit 6 separates
    // the two legal i128 tags. A small signed value is x * 256 + 11.
    pub(super) fn immediate_pair(&mut self) {
        self.ops(&[
            G(0),
            G(1),
            I::I64Or,
            K(64),
            I::I64And,
            I::I64Eqz,
            I::If(Block::Empty),
        ]);
    }

    // Adjust for one redundant tag. A signed overflow of this encoded
    // operation means only that the result must take the boxed path.
    pub(super) fn immediate_sum(&mut self, subtract: bool) {
        let result = self.temp();
        self.immediate_pair();
        self.ops(&[
            G(0),
            G(1),
            K(Ty::I128.tag().unwrap()),
            I::I64Sub,
            if subtract { I::I64Sub } else { I::I64Add },
            I::LocalTee(result),
            G(0),
            I::I64Xor,
            G(1),
            G(if subtract { 0 } else { result }),
            I::I64Xor,
            I::I64And,
            K(0),
            I::I64GeS,
            I::If(Block::Empty),
            G(result),
            I::Return,
            I::End,
            I::End,
        ]);
    }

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
        if self.imports.shared_codec && *ty == Ty::I128 {
            self.read_i128_limb(part);
        } else if (self.imports.numeric_reads
            && matches!(ty, Ty::I64 | Ty::U64 | Ty::I128 | Ty::U128))
            || (self.imports.wide_reads && matches!(ty, Ty::I256 | Ty::U256))
        {
            // A generic serializer accepts more tags than a typed accessor.
            // Require the complete object half-word just as in check().
            let object = ty.tag().unwrap() + 58;
            self.ops(&[I::I32WrapI64, I::I32Const(object as i32), I::I32Ne]);
            self.trap_if();
            // XDR writes the high limb first. Keep the chosen size and
            // offset private to the closed, typed decoder.
            let bytes = ty.integer().unwrap().0 as usize / 8;
            let offset = bytes - (part + 1) * 8;
            self.ops(&[G(0), K(adapters::u32val(bytes)), K(offset as i64)]);
            self.invoke(Helper::NumericRead);
        } else {
            self.host(accessors(ty).unwrap().1[part]);
        }
        self.ops(&[I::End]);
    }

    pub(super) fn pack_words(&mut self, ty: &Ty) {
        let (bits, signed) = ty.integer().unwrap();
        if !signed {
            // All bits above the 56-bit payload must be zero. OR the
            // discarded words together before the single zero test.
            self.ops(&[G(0), K(56), I::I64ShrU]);
            for high in 1..bits / 64 {
                self.ops(&[G(high), I::I64Or]);
            }
            self.ops(&[I::I64Eqz]);
        } else if bits == 64 {
            self.ops(&[G(0), K(8), I::I64Shl, K(8), I::I64ShrS, G(0), I::I64Eq]);
        } else {
            // The upper limb must be 0 or -1, and bits 55..63 of
            // the low limb must be the extension of that same sign.
            self.ops(&[
                G(1),
                K(1),
                I::I64Add,
                K(2),
                I::I64LtU,
                G(0),
                K(55),
                I::I64ShrS,
                G(1),
                I::I64Eq,
                I::I32And,
            ]);
            for high in 2..bits / 64 {
                self.ops(&[G(high), G(1), I::I64Eq, I::I32And]);
            }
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
        if self.imports.shared_codec && *ty == Ty::I128 {
            self.write_i128();
        } else if self.imports.writes.number(ty) {
            self.write_number(ty);
        } else {
            for i in (0..bits / 64).rev() {
                self.ops(&[G(i)]);
            }
            self.host(accessors(ty).unwrap().0);
        }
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
        if let Some(inputs) = self.shared_limbs {
            return inputs[id as usize][part];
        }
        let out = self.temp();
        self.ops(&[G(id)]);
        self.invoke(Helper::Word(ty.clone(), part));
        self.ops(&[S(out)]);
        out
    }

    pub(super) fn rotate(&mut self, ty: &Ty, left: bool) {
        let width = ty.integer().unwrap().0;
        if width <= 32 {
            self.ops(&[G(0), K(32), I::I64ShrU]);
            if width < 32 {
                // Repeat an 8- or 16-bit pattern across all 32 bits.
                // Every rotation therefore leaves the rotated narrow
                // pattern in the low lane, even for negative inputs.
                let mask = (1i64 << width) - 1;
                self.ops(&[K(mask), I::I64And, K(i64::from(u32::MAX) / mask), I::I64Mul]);
            }
            self.ops(&[
                I::I32WrapI64,
                G(1),
                K(32),
                I::I64ShrU,
                I::I32WrapI64,
                if left { I::I32Rotl } else { I::I32Rotr },
                I::I64ExtendI32U,
            ]);
            self.encode_stack(ty);
        } else if width == 64 {
            self.ops(&[G(0)]);
            self.invoke(Helper::Word(ty.clone(), 0));
            self.ops(&[
                G(1),
                K(32),
                I::I64ShrU,
                if left { I::I64Rotl } else { I::I64Rotr },
            ]);
            self.invoke(Helper::Pack(ty.clone()));
        } else if !left {
            // For a tagged u32 n, 8 - ((n << 32) | 4) is the tagged
            // wrapping negation. Modulo 128 that reverses the rotation.
            self.ops(&[G(0), K(8), G(1), I::I64Sub]);
            self.helper(&Call {
                op: Op::Bits(BitOp::Rotate { left: true }),
                args: vec![ty.clone(), Ty::U32],
                ret: ty.clone(),
            });
        } else {
            let lo = self.limb(0, ty, 0);
            let hi = self.limb(0, ty, 1);
            // Bit six exchanges whole limbs. Wasm masks the remaining
            // shifts to six bits. Splitting the cross shift as 1 and
            // 63-k gives zero rather than the other limb at distance 0.
            self.ops(&[
                G(1),
                K(32),
                I::I64ShrU,
                I::LocalTee(1),
                K(64),
                I::I64And,
                I::I32WrapI64,
                I::If(Block::Empty),
                G(hi),
                G(lo),
                S(hi),
                S(lo),
                I::End,
            ]);
            for (a, b) in [(lo, hi), (hi, lo)] {
                self.ops(&[
                    G(a),
                    G(1),
                    I::I64Shl,
                    G(b),
                    K(1),
                    I::I64ShrU,
                    K(63),
                    G(1),
                    I::I64Sub,
                    I::I64ShrU,
                    I::I64Or,
                ]);
            }
            self.invoke(Helper::Pack(ty.clone()));
        }
    }

    pub(super) fn word64(
        &mut self,
        op: &str,
        ty: &Ty,
        signed: bool,
        wrapping: bool,
        saturating: bool,
    ) {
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
            self.sum_overflow(a, b, result, op == "-", signed);
            self.finish_sum(&[result], a, op == "-", signed, saturating);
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
    fn sum_overflow(&mut self, a: u32, b: u32, out: u32, subtract: bool, signed: bool) {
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
    }

    // The overflow predicate is already on the stack. Signed addition
    // and subtraction can only overflow towards the sign of the first
    // operand. XOR its sign mask with MAX to obtain the correct boundary.
    // On the ordinary path do not construct or unpack a fallback object.
    fn finish_sum(
        &mut self,
        limbs: &[u32],
        top: u32,
        subtract: bool,
        signed: bool,
        saturating: bool,
    ) {
        if !saturating {
            return self.trap_if();
        }
        self.ops(&[I::If(Block::Empty)]);
        for (i, &slot) in limbs.iter().enumerate() {
            if signed {
                self.sign(top, true);
                self.ops(&[
                    K(if i + 1 == limbs.len() { i64::MAX } else { -1 }),
                    I::I64Xor,
                ]);
            } else {
                self.ops(&[K(if subtract { 0 } else { -1 })]);
            }
            self.ops(&[S(slot)]);
        }
        self.ops(&[I::End]);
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
    pub(super) fn word128(
        &mut self,
        op: &str,
        ty: &Ty,
        signed: bool,
        wrapping: bool,
        saturating: bool,
    ) {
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
                        self.sum_overflow(ah, bh, high, subtract, true);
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
                    }
                    self.finish_sum(&[low, high], ah, subtract, signed, saturating);
                }
            } else {
                self.ops(&[S(high)]);
            }
        }
        self.encode_words(&[low, high], ty);
    }

    fn shift128(&mut self, [a, ah]: [u32; 2], [low, high]: [u32; 2], left: bool, signed: bool) {
        self.ops(&[G(1), K(32), I::I64ShrU, I::LocalTee(1), K(128), I::I64GeU]);
        self.trap_if();
        self.shift_limbs([a, ah], [low, high], left, signed);
    }

    // The tuple decoder has already reduced the distance modulo the
    // input width. The normal shift uses the same body after its guard.
    pub(super) fn masked_shift(&mut self, ty: &Ty, source: [u32; 2], left: bool) {
        let (bits, signed) = ty.integer().unwrap();
        if bits == 64 {
            let op = if left {
                I::I64Shl
            } else if signed {
                I::I64ShrS
            } else {
                I::I64ShrU
            };
            self.ops(&[G(source[0]), G(1), op]);
            self.invoke(Helper::Pack(ty.clone()));
        } else {
            let result = [self.temp(), self.temp()];
            self.shift_limbs(source, result, left, signed);
            self.encode_words(&result, ty);
        }
    }

    fn shift_limbs(&mut self, [a, ah]: [u32; 2], [low, high]: [u32; 2], left: bool, signed: bool) {
        let shr = if signed { I::I64ShrS } else { I::I64ShrU };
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

impl Helper {
    // Delay only the primitive two-argument forms. These take no scratch
    // allocation and introduce no dependencies beyond imports or existing
    // word accessors. In particular raw obj_cmp and SDK types stay intact.
    pub(super) fn word_order(&self) -> Option<(&str, &Ty)> {
        let Self::Typed(Call {
            op: Op::Arithmetic(op),
            args,
            ..
        }) = self
        else {
            return None;
        };
        match args.as_slice() {
            [a @ (Ty::U64 | Ty::I64 | Ty::U128 | Ty::I128), b]
                if a == b
                    && matches!(
                        op.as_str(),
                        "==" | "!=" | "<" | "<=" | ">" | ">=" | "min" | "max"
                    ) =>
            {
                Some((op, a))
            }
            _ => None,
        }
    }
}

impl Body<'_> {
    // Compare complete payloads with the accessors already used by
    // arithmetic in this module. Only the high word carries a sign.
    // Select the original handles for min/max, preserving Ord's tie rule.
    pub(super) fn word_order(&mut self, op: &str, ty: &Ty) {
        let select = matches!(op, "min" | "max");
        let op = match op {
            "min" => "<=",
            "max" => ">",
            _ => op,
        };
        if (self.imports.shared_codec || self.imports.wide_reads) && *ty == Ty::I128 && !select {
            self.immediate_pair();
            self.ops(&[
                G(0),
                G(1),
                Self::word_comparison(op, ty),
                I::I64ExtendI32U,
                I::Return,
                I::End,
            ]);
        }
        if select {
            self.ops(&[G(0), G(1)]);
        }
        let load = |this: &mut Self, id, part| {
            this.ops(&[G(id)]);
            this.invoke(Helper::Word(ty.clone(), part));
        };
        if matches!(ty, Ty::U128 | Ty::I128) {
            let a = self.temp();
            let b = self.temp();
            load(self, 0, 1);
            self.ops(&[I::LocalTee(a)]);
            load(self, 1, 1);
            self.ops(&[
                I::LocalTee(b),
                I::I64Eq,
                I::If(Block::Result(w::ValType::I32)),
            ]);
            load(self, 0, 0);
            load(self, 1, 0);
            self.ops(&[
                Self::word_comparison(op, &Ty::U64),
                I::Else,
                G(a),
                G(b),
                Self::word_comparison(op, ty),
                I::End,
            ]);
        } else {
            load(self, 0, 0);
            load(self, 1, 0);
            self.ops(&[Self::word_comparison(op, ty)]);
        }
        self.ops(&[if select { I::Select } else { I::I64ExtendI32U }]);
    }
}
