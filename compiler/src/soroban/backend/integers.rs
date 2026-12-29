//! Soroban integers can be immediate or objects. Casts can expand either
//! representation into low-word-first, sign-extended 256 bits.
//! Checked conversions validate every high bit. Rust casts and shifts keep
//! the low destination word(s).
use super::*;
use I::{I64Const as K, LocalGet as G, LocalSet as S};

type Words = [u32; 4];

pub(super) fn accessors(ty: &Ty) -> Option<(&'static str, &'static [&'static str])> {
    use Ty::*;
    Some(match ty {
        U64 => ("obj_from_u64", &["obj_to_u64"]),
        I64 => ("obj_from_i64", &["obj_to_i64"]),
        Timepoint => ("timepoint_obj_from_u64", &["timepoint_obj_to_u64"]),
        Duration => ("duration_obj_from_u64", &["duration_obj_to_u64"]),
        U128 => (
            "obj_from_u128_pieces",
            &["obj_to_u128_lo64", "obj_to_u128_hi64"],
        ),
        I128 => (
            "obj_from_i128_pieces",
            &["obj_to_i128_lo64", "obj_to_i128_hi64"],
        ),
        U256 => (
            "obj_from_u256_pieces",
            &[
                "obj_to_u256_lo_lo",
                "obj_to_u256_lo_hi",
                "obj_to_u256_hi_lo",
                "obj_to_u256_hi_hi",
            ],
        ),
        I256 => (
            "obj_from_i256_pieces",
            &[
                "obj_to_i256_lo_lo",
                "obj_to_i256_lo_hi",
                "obj_to_i256_hi_lo",
                "obj_to_i256_hi_hi",
            ],
        ),
        _ => return None,
    })
}

impl Body<'_> {
    pub(super) fn literal(&mut self, ty: &Ty, s: &str) {
        let Some((width, signed)) = ty.integer() else {
            let payload = s.parse::<i64>().unwrap();
            let value = match ty {
                Ty::Bool => payload,
                Ty::Named(id) => {
                    (payload << 32)
                        | if matches!(&self.defs.types[id], Data::Enum(_, true)) {
                            3
                        } else {
                            4
                        }
                }
                _ => 2,
            };
            self.ops(&[K(value)]);
            return;
        };
        let wide = if signed {
            s.parse::<ethnum::I256>().unwrap().as_u256()
        } else {
            s.parse().unwrap()
        };
        let n = wide.as_i64();
        if width <= 32 {
            self.ops(&[K((n << 32) | ty.tag().unwrap())]);
        } else if (signed && (wide.as_i256() << 200u32) >> 200u32 == wide.as_i256())
            || (!signed && wide < (ethnum::U256::ONE << 56u32))
        {
            self.ops(&[K((n << 8) | ty.tag().unwrap())]);
        } else {
            for i in (0..(width / 64)).rev() {
                self.ops(&[K((wide >> (64 * i)).as_i64())])
            }
            self.host(accessors(ty).unwrap().0);
        }
    }

    pub(super) fn sign(&mut self, v: u32, signed: bool) {
        if signed {
            self.ops(&[G(v), K(63), I::I64ShrS]);
        } else {
            self.ops(&[K(0)]);
        }
    }

    // Host-wide arithmetic and explicit conversions only. Local primitive
    // operations can request just the limbs they need.
    pub(super) fn words(&mut self, id: u32, ty: &Ty) -> Words {
        let (width, signed) = ty.integer().unwrap();
        let n = width.div_ceil(64) as usize;
        let mut words = [0; 4];
        for i in 0..4 {
            words[i] = if i >= n {
                let dst = self.temp();
                if signed {
                    self.sign(words[n - 1], true);
                    self.ops(&[S(dst)]);
                }
                dst
            } else if width <= 32 {
                let dst = self.temp();
                self.ops(&[
                    G(id),
                    K(32),
                    if signed { I::I64ShrS } else { I::I64ShrU },
                    S(dst),
                ]);
                dst
            } else {
                self.limb(id, ty, i)
            };
        }
        words
    }

    fn object(&mut self, words: Words, ty: &Ty) {
        let (create, parts) = accessors(ty).unwrap();
        for &word in words[..parts.len()].iter().rev() {
            self.ops(&[G(word)]);
        }
        self.host(create)
    }

    fn pack(&mut self, words: Words, src_signed: bool, dst: &Ty) {
        let (bits, signed) = dst.integer().unwrap();
        let n = bits.div_ceil(64) as usize;
        if signed != src_signed {
            self.ops(&[G(words[3]), K(0), I::I64LtS]);
            self.trap_if();
            if signed && n < 4 {
                self.ops(&[G(words[n - 1]), K(0), I::I64LtS]);
                self.trap_if();
            }
        }
        for &high in &words[n..] {
            self.sign(words[n - 1], signed);
            self.ops(&[G(high), I::I64Ne]);
            self.trap_if();
        }
        if bits <= 32 {
            self.ops(&[
                G(words[0]),
                K(i64::from(64 - bits)),
                I::I64Shl,
                K(i64::from(64 - bits)),
                if signed { I::I64ShrS } else { I::I64ShrU },
                G(words[0]),
                I::I64Ne,
            ]);
            self.trap_if();
        }
        self.truncate(words, dst);
    }

    fn truncate(&mut self, words: Words, dst: &Ty) {
        if dst.integer().unwrap().0 <= 32 {
            self.encode_small(words[0], dst);
        } else {
            self.encode_words(&words, dst);
        }
    }

    // Sub-word integers travel as a 32-bit payload followed by a tag.
    // Match the full signed/unsigned 32-bit carrier, even when an inner
    // operation produces a value whose declared width is smaller.
    fn small_conversion(&mut self, source: &Ty, ty: &Ty, checked: bool) -> bool {
        let (from, negative) = source.integer().unwrap();
        let (bits, signed) = ty.integer().unwrap();
        if from > 32 {
            return false;
        }
        if bits > 32 {
            // The whole 32-bit carrier fits inside a wide 56-bit Val.
            // A signed-to-unsigned Rust cast can wrap and require an
            // object. Preserve that path even with a small input.
            if negative && !signed {
                if !checked {
                    return false;
                }
                self.ops(&[G(0), K(0), I::I64LtS]);
                self.trap_if();
            }
            self.ops(&[
                G(0),
                K(32),
                if negative { I::I64ShrS } else { I::I64ShrU },
                K(8),
                I::I64Shl,
                K(ty.tag().unwrap()),
                I::I64Or,
            ]);
            return true;
        }
        if checked {
            // Different signedness admits only the nonnegative overlap.
            // For a signed interval bias MIN to zero. The unsigned
            // comparison covers the whole low half, including tag bits.
            let width = match (negative, signed) {
                (false, true) => bits - 1,
                (true, false) => bits.min(31),
                _ => bits,
            };
            if width < 32 {
                self.ops(&[G(0)]);
                if negative && signed {
                    self.ops(&[K(1i64 << (bits + 31)), I::I64Add]);
                }
                self.ops(&[K(1i64 << (width + 32)), I::I64GeU]);
                self.trap_if();
            }
        }

        // A checked value already fits. Rust 'as' keeps the destination
        // bits, sign extending narrow signed values before retagging.
        self.ops(&[G(0)]);
        let mut mask = !0xffff_ffffi64;
        if !checked && bits < 32 {
            let k = i64::from(32 - bits);
            if signed {
                // Move the selected sign bit to bit 63, sign extend to
                // an untagged word and repack. The extra right shift
                // discards all 32 tag and minor bits without a wide mask.
                self.ops(&[
                    K(k),
                    I::I64Shl,
                    K(32 + k),
                    I::I64ShrS,
                    K(32),
                    I::I64Shl,
                    K(ty.tag().unwrap()),
                    I::I64Or,
                ]);
                return true;
            }
            mask = ((1i64 << bits) - 1) << 32;
        }
        self.ops(&[K(mask), I::I64And, K(ty.tag().unwrap()), I::I64Or]);
        true
    }

    pub(super) fn int_cast(&mut self, source: &Ty, ty: &Ty) {
        if self.small_conversion(source, ty, false) {
            return;
        }
        let words = self.words(0, source);
        self.truncate(words, ty);
    }

    pub(super) fn convert_number(&mut self, source: &Ty, ty: &Ty) {
        if self.small_conversion(source, ty, true) {
            return;
        }
        let words = self.words(0, source);
        self.pack(words, source.integer().unwrap().1, ty);
    }

    pub(super) fn argument(&mut self, id: u32, ty: &Ty, raw: &str) {
        match raw {
            "i64" | "u64" => {
                let words = self.words(id, ty);
                self.ops(&[G(words[0])]);
            }
            "StorageType" | "ContractTtlExtension" => self.ops(&[G(id), K(32), I::I64ShrU]),
            _ if raw.ends_with("Object") && accessors(ty).is_some() => {
                let words = self.words(id, ty);
                self.object(words, ty)
            }
            _ => self.ops(&[G(id)]),
        }
    }

    // SymbolSmall is right aligned. Its six-bit alphabet starts with '_',
    // whereas the SDK compares decoded characters (0..9, A..Z, _, a..z).
    // Read the body from the end, building a left-aligned 54-bit key
    // with zero padding so a proper prefix sorts first.
    fn small_symbol_key(&mut self, operand: u32, ordered: bool) -> u32 {
        let [bits, rank, k] = std::array::from_fn(|_| self.temp());
        self.ops(&[
            G(operand),
            K(8),
            I::I64ShrU,
            S(bits),
            I::Loop(Block::Empty),
            G(bits),
            K(63),
            I::I64And,
            I::LocalTee(k),
            I::I32WrapI64,
            I::If(Block::Empty),
        ]);
        // The ordering weights permute the nonzero codes. Equality only
        // requires the codes themselves, still skipping every zero group.
        if ordered {
            self.ops(&[
                K(37),
                G(k),
                G(k),
                K(38),
                I::I64LtU,
                I::I64ExtendI32U,
                I::I64Sub,
                G(k),
                K(1),
                I::I64Eq,
                I::Select,
            ]);
        } else {
            self.ops(&[G(k)]);
        }
        self.ops(&[
            K(48),
            I::I64Shl,
            G(rank),
            K(6),
            I::I64ShrU,
            I::I64Or,
            S(rank),
            I::End,
            G(bits),
            K(6),
            I::I64ShrU,
            I::LocalTee(bits),
            I::I64Eqz,
            I::I32Eqz,
            I::BrIf(0),
            I::End,
        ]);
        rank
    }

    pub(super) fn word_comparison(op: &str, ty: &Ty) -> I<'static> {
        let signed = ty.integer().is_some_and(|(_, s)| s);
        match op {
            "==" => I::I64Eq,
            "!=" => I::I64Ne,
            "<" if !signed => I::I64LtU,
            "<=" if !signed => I::I64LeU,
            ">" if !signed => I::I64GtU,
            ">=" if !signed => I::I64GeU,
            "<" => I::I64LtS,
            "<=" => I::I64LeS,
            ">" => I::I64GtS,
            _ => I::I64GeS,
        }
    }
    fn compare(&mut self, op: &str, ty: &Ty) {
        let cmp = || Self::word_comparison(op, ty);
        // These types have no object form. Their canonical tag is constant
        // for both operands (or the entire boolean word is 0/1).
        if matches!(
            ty,
            Ty::U8
                | Ty::I8
                | Ty::U16
                | Ty::I16
                | Ty::U32
                | Ty::I32
                | Ty::Char
                | Ty::Ordering
                | Ty::DisjointError
                | Ty::Bool
                | Ty::Void
        ) || ty.parse_tag()
        {
            self.ops(&[G(0), G(1), cmp(), I::I64ExtendI32U]);
            return;
        }
        self.ops(&[
            G(0),
            G(1),
            I::I64Or,
            K(64),
            I::I64And,
            I::I64Eqz,
            I::If(Block::Result(I64)),
        ]);
        let (left, right) = if *ty == Ty::Symbol {
            let ordered = !matches!(op, "==" | "!=");
            (
                self.small_symbol_key(0, ordered),
                self.small_symbol_key(1, ordered),
            )
        } else {
            (0, 1)
        };
        self.ops(&[
            G(left),
            G(right),
            cmp(),
            I::I64ExtendI32U,
            I::Else,
            G(0),
            G(1),
        ]);
        self.host("obj_cmp");
        let signed_cmp = match op {
            "<" => I::I64LtS,
            "<=" => I::I64LeS,
            ">" => I::I64GtS,
            ">=" => I::I64GeS,
            _ => cmp(),
        };
        self.ops(&[K(0), signed_cmp, I::I64ExtendI32U, I::End]);
    }

    pub(super) fn arithmetic(&mut self, op: &str, ty: &Ty) {
        let (width, signed) = ty.integer().unwrap_or((0, false));
        if matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=") {
            return self.compare(op, ty);
        }
        if matches!(op, "min" | "max") {
            // Keep the original tagged value, including object-backed words.
            self.ops(&[G(0), G(1)]);
            // Ord::min takes the first equal operand, max takes the last.
            // Equal SDK objects may have distinct relative handles.
            self.compare(if op == "min" { "<=" } else { ">" }, ty);
            self.ops(&[I::I32WrapI64, I::Select]);
            return;
        }
        if matches!(op, "midpoint" | "abs_diff") {
            return self.distance(ty, op == "midpoint");
        }
        if matches!(op, "pow" | "wrapping_pow") {
            return self.power(ty, op == "wrapping_pow");
        }
        let wrapping = op.starts_with("wrapping_");
        let saturating = op.starts_with("saturating_");
        let op = match op {
            "wrapping_add" | "saturating_add" => "+",
            "wrapping_sub" | "saturating_sub" => "-",
            "wrapping_mul" | "saturating_mul" => "*",
            _ => op,
        };
        if saturating && width <= 32 {
            return self.clamp_small(op, ty, width, signed);
        }
        if width <= 32 {
            return self.word32(op, ty, signed, wrapping);
        }
        if saturating && op == "*" {
            return self.saturating_product(ty, None);
        }
        if width == 64 {
            return self.word64(op, ty, signed, wrapping, saturating);
        }
        if width == 128 && op == "*" {
            return self.multiply128(ty, signed, wrapping);
        }
        if width == 128 && matches!(op, "+" | "-" | "<<" | ">>" | "&" | "|" | "^") {
            return self.word128(op, ty, signed, wrapping, saturating);
        }
        if width == 128 {
            debug_assert!(matches!(op, "/" | "%" | "rem_euclid"));
            return self.division128(op, ty);
        }
        debug_assert_eq!(width, 256);
        let prefix = if signed { "i256" } else { "u256" };
        if !matches!(op, "&" | "|" | "^") {
            // A representable result can return directly. On a miss pass
            // the original Vals through the unmodified SDK error path.
            self.wide_immediate(op, ty, signed);
            if self.optional {
                if matches!(op, "<<" | ">>") {
                    self.ops(&[G(1), K(32), I::I64ShrU, K(256), I::I64GeU]);
                    self.trap_if();
                } else if matches!(op, "/" | "%" | "rem_euclid") {
                    let x = self.words(0, ty);
                    let y = self.words(1, ty);
                    self.check_division(x, y, signed);
                }
            }
            let method = match op {
                "+" => "add",
                "-" => "sub",
                "*" => "mul",
                "/" => "div",
                "%" | "rem_euclid" => "rem_euclid",
                "<<" => "shl",
                _ => "shr",
            };
            let checked = if self.optional && matches!(op, "+" | "-" | "*") {
                "checked_"
            } else {
                ""
            };
            self.ops(&[G(0), G(1)]);
            return self.host(&format!("{prefix}_{checked}{method}"));
        }

        let x = self.words(0, ty);
        let y = self.words(1, ty);

        for (a, b) in x.into_iter().zip(y) {
            self.ops(&[
                G(a),
                G(b),
                match op {
                    "&" => I::I64And,
                    "|" => I::I64Or,
                    _ => I::I64Xor,
                },
                S(a),
            ]);
        }
        self.pack(x, signed, ty);
    }

    fn check_division(&mut self, x: Words, y: Words, signed: bool) {
        let high = x.len() - 1;
        self.ops(&[G(y[0])]);
        for &word in &y[1..=high] {
            self.ops(&[G(word), I::I64Or]);
        }
        self.ops(&[I::I64Eqz]);
        self.trap_if();
        if signed {
            self.ops(&[G(x[high]), K(i64::MIN), I::I64Eq]);
            for &word in &x[..high] {
                self.ops(&[G(word), I::I64Eqz, I::I32And]);
            }
            for &word in &y[..=high] {
                self.ops(&[G(word), K(-1), I::I64Eq, I::I32And]);
            }
            self.trap_if();
        }
    }
}

impl Body<'_> {
    // Keep the operands on the Wasm stack. Both 32-bit inputs, including
    // the full unsigned product, fit in a single 64-bit computation.
    fn scalar_pair(&mut self, op: &str, ty: &Ty, wrapping: bool) {
        let (bits, signed) = ty.integer().unwrap();
        let operator = match op {
            "+" => I::I64Add,
            "-" => I::I64Sub,
            "*" => I::I64Mul,
            "&" => I::I64And,
            "|" => I::I64Or,
            _ => I::I64Xor,
        };
        let logical = matches!(op, "&" | "|" | "^");
        let shr = if signed { I::I64ShrS } else { I::I64ShrU };
        if bits == 32 && (logical || wrapping) {
            // The high half of a bitwise operation is independent of
            // the tag and minor bits. For sums and differences, clearing
            // the second low half prevents a carry or borrow. For a
            // product shift only the first operand down. Its partner
            // retains the factor 2^32, leaving the low half zero.
            let high = K(!i64::from(u32::MAX));
            self.ops(&[G(0)]);
            if op == "*" {
                self.ops(&[K(32), I::I64ShrU]);
            }
            self.ops(&[G(1)]);
            if !logical {
                self.ops(&[high.clone(), I::I64And]);
            }
            self.ops(&[operator]);
            if op != "*" {
                self.ops(&[high, I::I64And]);
            }
            self.ops(&[K(ty.tag().unwrap()), I::I64Or]);
            return;
        }
        self.ops(&[G(0), K(32), shr.clone(), G(1), K(32), shr, operator]);
        if !logical && !wrapping {
            let result = self.temp();
            self.ops(&[S(result)]);
            if op == "-" && bits == 32 && !signed {
                // The difference of two zero-extended u32s lies in
                // [-u32::MAX, u32::MAX]. Only a negative result fails.
                self.ops(&[G(result), K(0), I::I64LtS]);
                self.trap_if();
            } else {
                self.check_small(result, bits, signed);
            }
            // The successful result fits its destination, including a
            // sign-extended narrow temporary. Do not narrow it twice.
            self.ops(&[G(result), K(32), I::I64Shl, K(ty.tag().unwrap()), I::I64Or]);
        } else {
            self.encode_stack(ty);
        }
    }

    // Signed arithmetic fits exactly in i64. Unsigned addition and
    // multiplication fit in u64. An unsigned difference fits in i64.
    fn clamp_small(&mut self, op: &str, ty: &Ty, bits: u32, signed: bool) {
        let result = self.temp();
        let shr = if signed { I::I64ShrS } else { I::I64ShrU };
        self.ops(&[
            G(0),
            K(32),
            shr.clone(),
            G(1),
            K(32),
            shr,
            match op {
                "+" => I::I64Add,
                "-" => I::I64Sub,
                _ => I::I64Mul,
            },
            S(result),
        ]);
        if signed || op == "-" {
            let min = if signed { -(1i64 << (bits - 1)) } else { 0 };
            self.ops(&[K(min), G(result), G(result), K(min), I::I64LtS, I::Select]);
            if signed {
                self.ops(&[S(result)]);
            }
        }
        if signed || op != "-" {
            let max = (1i64 << (bits - u32::from(signed))) - 1;
            self.ops(&[
                K(max),
                G(result),
                G(result),
                K(max),
                if signed { I::I64GtS } else { I::I64GtU },
                I::Select,
            ]);
        }
        // Clamping already established the width, including the sign.
        self.ops(&[K(32), I::I64Shl, K(ty.tag().unwrap()), I::I64Or]);
    }

    // Two 32-bit operands (including their product) fit in one Wasm i64.
    // Keeping this path in the VM avoids allocating 256-bit host objects for
    // common counters, indexes, shifts and loop bounds.
    fn word32(&mut self, op: &str, ty: &Ty, signed: bool, wrapping: bool) {
        if matches!(op, "+" | "-" | "*" | "&" | "|" | "^") {
            return self.scalar_pair(op, ty, wrapping);
        }
        let bits = ty.integer().unwrap().0;
        let a = self.temp();
        let b = self.temp();
        let shift = matches!(op, "<<" | ">>");
        let shr = if signed { I::I64ShrS } else { I::I64ShrU };
        self.ops(&[
            G(0),
            K(32),
            shr.clone(),
            S(a),
            G(1),
            K(32),
            if shift { I::I64ShrU } else { shr.clone() },
            S(b),
        ]);
        if shift {
            self.ops(&[G(b), K(bits.into()), I::I64GeU]);
            self.trap_if();
        }
        if matches!(op, "/" | "%" | "rem_euclid") {
            self.ops(&[G(b), I::I64Eqz]);
            self.trap_if();
            if signed {
                self.ops(&[
                    G(a),
                    K(-(1i64 << (bits - 1))),
                    I::I64Eq,
                    G(b),
                    K(-1),
                    I::I64Eq,
                    I::I32And,
                ]);
                self.trap_if();
            }
        }
        self.ops(&[
            G(a),
            G(b),
            match op {
                "/" => I::I64DivS,
                "%" | "rem_euclid" => I::I64RemS,
                "<<" => I::I64Shl,
                _ => shr,
            },
            S(a),
        ]);
        if signed && op == "rem_euclid" {
            self.positive_remainder(a, b);
        }
        self.encode_small(a, ty);
    }

    // Narrow casts and wrapping arithmetic share the exact same
    // sign extension. Clear all tag and minor bits before adding the tag.
    pub(super) fn encode_small(&mut self, a: u32, ty: &Ty) {
        self.ops(&[G(a)]);
        self.encode_stack(ty);
    }

    pub(super) fn encode_stack(&mut self, ty: &Ty) {
        let (bits, signed) = ty.integer().unwrap();
        // Align the selected payload once. For a narrow value the
        // initial left shift clears at least 32 low bits. Shifting
        // back by only 32-width leaves that low half available for
        // the tag, even after sign extension.
        self.ops(&[K(i64::from(64 - bits)), I::I64Shl]);
        if bits < 32 {
            self.ops(&[
                K(i64::from(32 - bits)),
                if signed { I::I64ShrS } else { I::I64ShrU },
            ]);
        }
        self.ops(&[K(ty.tag().unwrap()), I::I64Or]);
    }

    pub(super) fn check_small(&mut self, a: u32, bits: u32, signed: bool) {
        if signed && bits == 32 {
            self.ops(&[G(a), I::I32WrapI64, I::I64ExtendI32S, G(a), I::I64Ne]);
        } else if signed {
            // Adding the sign bit maps exactly the signed interval
            // into [0,2^bits), including negative values via wraparound.
            self.ops(&[
                G(a),
                K(1i64 << (bits - 1)),
                I::I64Add,
                K(1i64 << bits),
                I::I64GeU,
            ]);
        } else {
            self.ops(&[G(a), K((1i64 << bits) - 1), I::I64GtU]);
        }
        self.trap_if();
    }
}
