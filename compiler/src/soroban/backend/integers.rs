//! Soroban integers can be immediate or objects. Internally the adapters
//! expand both representations into low-word-first, sign-extended 256 bits.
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
        if width == 32 {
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
    fn words(&mut self, id: u32, ty: &Ty) -> Words {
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
            } else if width == 32 {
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
        if bits == 32 {
            self.ops(&[
                G(words[0]),
                K(32),
                I::I64Shl,
                K(32),
                if signed { I::I64ShrS } else { I::I64ShrU },
                G(words[0]),
                I::I64Ne,
            ]);
            self.trap_if();
        }
        self.truncate(words, dst);
    }

    fn truncate(&mut self, words: Words, dst: &Ty) {
        if dst.integer().unwrap().0 == 32 {
            self.ops(&[
                G(words[0]),
                K(32),
                I::I64Shl,
                K(dst.tag().unwrap()),
                I::I64Or,
            ]);
        } else {
            self.encode_words(&words, dst);
        }
    }

    pub(super) fn int_cast(&mut self, source: &Ty, ty: &Ty) {
        let words = self.words(0, source);
        self.truncate(words, ty);
    }

    pub(super) fn convert_number(&mut self, source: &Ty, ty: &Ty) {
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

    fn compare(&mut self, op: &str, signed: bool) {
        let cmp = || match op {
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
        };
        self.ops(&[
            G(0),
            G(1),
            I::I64Or,
            K(64),
            I::I64And,
            I::I64Eqz,
            I::If(Block::Result(I64)),
            G(0),
            G(1),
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
            return self.compare(op, signed);
        }
        if matches!(op, "min" | "max") {
            // Keep the original tagged value, including object-backed words.
            self.ops(&[G(0), G(1)]);
            self.compare(if op == "min" { "<" } else { ">" }, signed);
            self.ops(&[I::I32WrapI64, I::Select]);
            return;
        }
        if matches!(op, "pow" | "wrapping_pow") {
            return self.power(ty, op == "wrapping_pow");
        }
        let wrapping = op.starts_with("wrapping_");
        let op = match op {
            "wrapping_add" => "+",
            "wrapping_sub" => "-",
            "wrapping_mul" => "*",
            _ => op,
        };
        if width == 32 {
            return self.word32(op, ty, signed, wrapping);
        }
        if width == 64 {
            return self.word64(op, ty, signed, wrapping);
        }
        if width == 128 && op == "*" {
            return self.multiply128(ty, signed, wrapping);
        }
        if width == 128 && matches!(op, "+" | "-" | "<<" | ">>" | "&" | "|" | "^") {
            return self.word128(op, ty, signed, wrapping);
        }
        let prefix = if signed { "i256" } else { "u256" };
        if width == 256 && !matches!(op, "&" | "|" | "^") {
            // SDK wide methods pass their Vals straight to the host. Keep
            // its specific arithmetic error on invalid arguments. Only
            // checked division and shifts have guest-side preconditions.
            if self.optional {
                if matches!(op, "<<" | ">>") {
                    self.ops(&[G(1), K(32), I::I64ShrU, K(256), I::I64GeU]);
                    self.trap_if();
                } else if matches!(op, "/" | "%" | "rem_euclid") {
                    let x = self.words(0, ty);
                    let y = self.words(1, ty);
                    self.check_division(x, y, 3, signed);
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
        if matches!(op, "&" | "|" | "^") {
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
            return self.pack(x, signed, ty);
        }

        // Primitive i128 and u128 divide in widened host words. Rust traps
        // in the guest on a zero divisor or signed MIN / -1. Check first,
        // including for the remainder where a result of zero would fit.
        self.check_division(x, y, 1, signed);
        let wide = if signed { Ty::I256 } else { Ty::U256 };
        if op == "%" && signed {
            // Rust's % follows the dividend. The host provides Euclidean
            // remainder, so derive the signed remainder from the quotient.
            self.object(x, &wide);
            self.object(x, &wide);
            self.object(y, &wide);
            self.host("i256_div");
            self.object(y, &wide);
            self.host("i256_mul");
            self.host("i256_sub");
        } else {
            self.object(x, &wide);
            self.object(y, &wide);
            let method = if op == "/" { "div" } else { "rem_euclid" };
            self.host(&format!("{prefix}_{method}"));
        }
        let v = self.temp();
        self.ops(&[S(v)]);
        // The checks above exclude the sole out-of-range quotient. Both
        // kinds of remainder fit in the original type.
        let low = self.limb(v, &wide, 0);
        let high = self.limb(v, &wide, 1);
        self.encode_words(&[low, high], ty);
    }

    fn check_division(&mut self, x: Words, y: Words, high: usize, signed: bool) {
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
    // Two 32-bit operands (including their product) fit in one Wasm i64.
    // Keeping this path in the VM avoids allocating 256-bit host objects for
    // common counters, indexes, shifts and loop bounds.
    fn word32(&mut self, op: &str, ty: &Ty, signed: bool, wrapping: bool) {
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
            self.ops(&[G(b), K(32), I::I64GeU]);
            self.trap_if();
        }
        if matches!(op, "/" | "%" | "rem_euclid") {
            self.ops(&[G(b), I::I64Eqz]);
            self.trap_if();
            if signed {
                self.ops(&[
                    G(a),
                    K(i32::MIN.into()),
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
                "+" => I::I64Add,
                "-" => I::I64Sub,
                "*" => I::I64Mul,
                "/" => I::I64DivS,
                "%" | "rem_euclid" => I::I64RemS,
                "<<" => I::I64Shl,
                ">>" => shr,
                "&" => I::I64And,
                "|" => I::I64Or,
                _ => I::I64Xor,
            },
            S(a),
        ]);
        if signed && op == "rem_euclid" {
            self.positive_remainder(a, b);
        }
        if !wrapping && matches!(op, "+" | "-" | "*") {
            self.check32(a, signed);
        }
        self.ops(&[G(a), K(32), I::I64Shl, K(ty.tag().unwrap()), I::I64Or]);
    }

    pub(super) fn check32(&mut self, a: u32, signed: bool) {
        if signed {
            self.ops(&[G(a), I::I32WrapI64, I::I64ExtendI32S, G(a), I::I64Ne]);
        } else {
            self.ops(&[G(a), K(i64::from(u32::MAX)), I::I64GtU]);
        }
        self.trap_if();
    }
}
