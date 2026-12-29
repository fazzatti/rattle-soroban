//! Straight-line ASCII operations on the low byte of a U32Val payload.
//! No host calls, table loads or changes to the guest's scratch memory.
use super::*;
use I::LocalTee as T;

impl Body<'_> {
    fn ascii_byte(&mut self, arg: u32) {
        // The tag, minor and every discarded high bit are irrelevant.
        self.ops(&[G(arg), K(24), I::I64Shl, K(56), I::I64ShrU]);
    }

    fn ascii_range(&mut self, first: u8, last: u8) {
        // Values below first underflow and fail the unsigned comparison.
        self.ops(&[
            K(i64::from(first)),
            I::I64Sub,
            K(i64::from(last - first) + 1),
            I::I64LtU,
        ]);
    }

    fn ascii_letters(&mut self, last: u8) {
        self.ops(&[K(32), I::I64Or]);
        self.ascii_range(b'a', last);
    }

    fn ascii_mask(&mut self, slot: u32, members: &[u8]) {
        let mask = members
            .iter()
            .fold(0i64, |bits, &byte| bits | (1i64 << byte));
        // Wasm reduces the shift modulo 64. AND with the comparison's
        // 0/1 result to retain just the low bit, and only below 64.
        self.ops(&[
            G(slot),
            K(64),
            I::I64LtU,
            K(mask),
            G(slot),
            I::I64ShrU,
            I::I32WrapI64,
            I::I32And,
        ]);
    }

    pub(super) fn ascii(&mut self, op: AsciiOp) {
        use AsciiOp::*;
        self.ascii_byte(0);
        let x = self.temp();
        match op {
            IsAscii => self.ops(&[K(128), I::I64LtU]),
            IsLowercase => self.ascii_range(b'a', b'z'),
            IsUppercase => self.ascii_range(b'A', b'Z'),
            IsAlphabetic => self.ascii_letters(b'z'),
            IsDigit => self.ascii_range(b'0', b'9'),
            IsGraphic => self.ascii_range(33, 126),
            IsAlphanumeric | IsHexDigit | IsPunctuation => {
                self.ops(&[T(x)]);
                self.ascii_letters(if op == IsHexDigit { b'f' } else { b'z' });
                self.ops(&[G(x)]);
                self.ascii_range(b'0', b'9');
                self.ops(&[I::I32Or]);
                if op == IsPunctuation {
                    self.ops(&[I::I32Eqz, G(x)]);
                    self.ascii_range(33, 126);
                    self.ops(&[I::I32And]);
                }
            }
            IsControl => self.ops(&[T(x), K(32), I::I64LtU, G(x), K(127), I::I64Eq, I::I32Or]),
            IsWhitespace => {
                self.ops(&[S(x)]);
                self.ascii_mask(x, b"\t\n\x0c\r ");
            }
            ToLower | ToUpper => {
                self.ops(&[T(x), K(32), I::I64Xor, G(x), G(x)]);
                let first = if op == ToLower { b'A' } else { b'a' };
                self.ascii_range(first, first + 25);
                self.ops(&[I::Select]);
            }
            EqualIgnoreCase => {
                // For a letter, the other case differs exactly in bit 5.
                // Keep every bit significant for punctuation and non-ASCII.
                self.ops(&[T(x)]);
                self.ascii_byte(1);
                self.ops(&[I::I64Xor, K(!32), K(-1), G(x)]);
                self.ascii_letters(b'z');
                self.ops(&[I::Select, I::I64And, I::I64Eqz]);
            }
            EscapeWidth => {
                // One printable byte or four bytes of \xNN, overridden
                // by the six two-byte escapes, including backslash.
                self.ops(&[S(x), K(2), K(1), K(4), G(x)]);
                self.ascii_range(32, 126);
                self.ops(&[I::Select]);
                self.ascii_mask(x, b"\t\n\r\"'");
                self.ops(&[G(x), K(i64::from(b'\\')), I::I64Eq, I::I32Or, I::Select]);
            }
        }
        if matches!(op, ToLower | ToUpper | EscapeWidth) {
            self.ops(&[K(32), I::I64Shl, K(4), I::I64Or]);
        } else {
            self.ops(&[I::I64ExtendI32U]);
        }
    }
}
