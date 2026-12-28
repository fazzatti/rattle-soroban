//! Protocol 30 guest formatting. Build each scalar backwards in a small
//! scratch slice, then pass only the initialized suffix to the host. Raw
//! Val formatting never dereferences a guest-relative object handle.
use super::{adapters::u32val, *};
use stellar_xdr::{ScErrorCode, ScErrorType};
use I::{I32Const as P, I64Const as K, LocalGet as G, LocalSet as S, LocalTee as T};

mod bytes;
mod values;
mod wide;

fn at(offset: usize) -> w::MemArg {
    w::MemArg {
        offset: offset as u64,
        align: 0,
        memory_index: 0,
    }
}

// Small tags 0..14, object tags 64..79 and one fallback entry. These
// strings include the opening punctuation (or the complete literal).
const PREFIXES: [&str; 32] = [
    "False",
    "True",
    "Void",
    "Error(",
    "U32(",
    "I32(",
    "U64(",
    "I64(",
    "Timepoint(",
    "Duration(",
    "U128(",
    "I128(",
    "U256(",
    "I256(",
    "Symbol(",
    "U64(obj#",
    "I64(obj#",
    "Timepoint(obj#",
    "Duration(obj#",
    "U128(obj#",
    "I128(obj#",
    "U256(obj#",
    "I256(obj#",
    "Bytes(obj#",
    "String(obj#",
    "Symbol(obj#",
    "Vec(obj#",
    "Map(obj#",
    "Address(obj#",
    "MuxedAddress(obj#",
    "ExecutableTag(obj#",
    "Bad(tag=",
];

impl Body<'_> {
    pub(super) fn render(&mut self, how: &Render) {
        match *how {
            Render::Val => self.render_val(),
            Render::ValList => self.render_val_list(0),
            Render::ValLists(fields) => self.render_val_lists(fields),
            Render::AuthLists(ref fields) => self.render_auth_lists(fields),
            Render::AuthArgs(ref ty) => self.authorization_args(ty),
            Render::Wide(ref ty) => self.render_wide(ty),
            Render::Decimal { signed } => {
                // The largest possible text is "-2147483648".
                let end = self.imports.values(2) + 16;
                let (cursor, value) = (self.temp(), self.temp());
                self.ops(&[
                    K(end as i64),
                    S(cursor),
                    G(0),
                    K(32),
                    if signed { I::I64ShrS } else { I::I64ShrU },
                    S(value),
                ]);
                self.decimal(cursor, value, signed);
                self.render_slice(cursor, end);
            }
            Render::Bytes { array } => self.render_bytes(array),
        }
    }

    fn render_slice(&mut self, cursor: u32, end: usize) {
        self.ops(&[
            G(cursor),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
            K(end as i64),
            G(cursor),
            I::I64Sub,
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
        ]);
        self.host("bytes_new_from_linear_memory");
    }

    // Reserve space immediately before the initialized suffix, leaving
    // the destination address on the Wasm operand stack.
    fn prepend(&mut self, cursor: u32, n: i64) {
        self.ops(&[G(cursor), K(n), I::I64Sub, T(cursor), I::I32WrapI64]);
    }

    fn punctuation(&mut self, cursor: u32, byte: u8) {
        self.prepend(cursor, 1);
        self.ops(&[K(byte.into()), I::I64Store8(at(0))]);
    }

    fn comma(&mut self, cursor: u32) {
        self.prepend(cursor, 2);
        self.ops(&[K(u16::from_le_bytes(*b", ").into()), I::I64Store16(at(0))]);
    }

    fn decimal(&mut self, cursor: u32, value: u32, signed: bool) {
        let negative = self.temp();
        if signed {
            self.ops(&[
                G(value),
                K(0),
                I::I64LtS,
                I::I64ExtendI32U,
                T(negative),
                I::I32WrapI64,
                I::If(Block::Empty),
                K(0),
                G(value),
                I::I64Sub,
                S(value),
                I::End,
            ]);
        }
        self.ops(&[I::Loop(Block::Empty)]);
        self.prepend(cursor, 1);
        self.ops(&[
            G(value),
            K(10),
            I::I64RemU,
            K(48),
            I::I64Add,
            I::I64Store8(at(0)),
            G(value),
            K(10),
            I::I64DivU,
            T(value),
            K(0),
            I::I64Ne,
            I::BrIf(0),
            I::End,
        ]);
        if signed {
            self.ops(&[G(negative), I::I32WrapI64, I::If(Block::Empty)]);
            self.punctuation(cursor, b'-');
            self.ops(&[I::End]);
        }
    }

    // All strings are immutable. Store relative u16 offsets including
    // an end sentinel, followed by the concatenated names.
    fn render_table(&mut self) -> usize {
        let mut index = Vec::new();
        let mut bytes = Vec::new();
        for name in PREFIXES
            .into_iter()
            .chain(ScErrorType::VARIANTS_STR)
            .chain(ScErrorCode::VARIANTS_STR)
        {
            index.extend((bytes.len() as u16).to_le_bytes());
            bytes.extend_from_slice(name.as_bytes());
        }
        index.extend((bytes.len() as u16).to_le_bytes());
        index.extend(bytes);
        self.intern_bytes(&index)
    }

    fn render_name(&mut self, cursor: u32, table: usize, bias: usize, index: u32) {
        let head = table + bias * 2;
        let strings = table
            + (PREFIXES.len() + ScErrorType::VARIANTS.len() + ScErrorCode::VARIANTS.len() + 1) * 2;
        let (start, size) = (self.temp(), self.temp());
        self.ops(&[
            G(index),
            K(1),
            I::I64Shl,
            I::I32WrapI64,
            I::I64Load16U(at(head)),
            S(start),
            G(cursor),
            G(index),
            K(1),
            I::I64Shl,
            I::I32WrapI64,
            I::I64Load16U(at(head + 2)),
            G(start),
            I::I64Sub,
            T(size),
            I::I64Sub,
            T(cursor),
            I::I32WrapI64,
            P(strings as i32),
            G(start),
            I::I32WrapI64,
            I::I32Add,
            G(size),
            I::I32WrapI64,
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
        ]);
    }

    fn render_error(&mut self, slot: u32, cursor: u32, table: usize) {
        let (kind, code) = (self.temp(), self.temp());
        let kinds = ScErrorType::VARIANTS.len();
        let codes = ScErrorCode::VARIANTS.len();
        // Error::fmt casts major to i32, even for a contract error.
        self.ops(&[
            G(slot),
            K(8),
            I::I64ShrU,
            K(0xff_ffff),
            I::I64And,
            S(kind),
            G(slot),
            K(32),
            I::I64ShrS,
            S(code),
            G(kind),
            I::I64Eqz,
            G(code),
            K(codes as i64),
            I::I64GeU,
            I::I32Or,
            I::If(Block::Empty),
        ]);
        self.decimal(cursor, code, true);
        self.punctuation(cursor, b'#');
        self.ops(&[I::Else]);
        self.render_name(cursor, table, PREFIXES.len() + kinds, code);
        self.ops(&[I::End]);
        self.comma(cursor);
        self.ops(&[G(kind), K(kinds as i64), I::I64GeU, I::If(Block::Empty)]);
        self.decimal(cursor, kind, false);
        self.punctuation(cursor, b'#');
        self.ops(&[I::Else]);
        self.render_name(cursor, table, PREFIXES.len(), kind);
        self.ops(&[I::End]);
    }

    fn render_radix(&mut self, cursor: u32, value: u32, alphabet: usize, bits: u32) {
        let digit = self.temp();
        self.ops(&[
            I::Loop(Block::Empty),
            G(value),
            K((1 << bits) - 1),
            I::I64And,
            S(digit),
        ]);
        if bits == 6 {
            // SymbolSmallIter skips every zero digit, including embedded
            // padding in ill-formed words. A zero hex nibble is significant.
            self.ops(&[G(digit), I::I32WrapI64, I::If(Block::Empty)]);
        }
        self.prepend(cursor, 1);
        self.ops(&[
            G(digit),
            I::I32WrapI64,
            I::I64Load8U(at(alphabet)),
            I::I64Store8(at(0)),
        ]);
        if bits == 6 {
            self.ops(&[I::End]);
        }
        self.ops(&[
            G(value),
            K(bits.into()),
            I::I64ShrU,
            T(value),
            K(0),
            I::I64Ne,
            I::BrIf(0),
            I::End,
        ]);
    }

    fn val_tables(&mut self) -> [usize; 4] {
        let table = self.render_table();
        let alphabet =
            self.intern_bytes(b"\0_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz");
        let hex = self.intern_bytes(b"0123456789abcdef");
        let separator = self.intern_bytes(b",body=");
        [table, alphabet, hex, separator]
    }

    fn render_val(&mut self) {
        let tables = self.val_tables();
        // Longest fields are bounded by the XDR error names or the 14
        // hex digits of a bad body. 48 bytes also fit the longest handle.
        let end = self.imports.values(6) + 48;
        let cursor = self.temp();
        self.ops(&[K(end as i64), S(cursor)]);
        self.prepend_val(0, cursor, tables);
        self.render_slice(cursor, end);
    }

    fn prepend_val(
        &mut self,
        slot: u32,
        cursor: u32,
        [table, alphabet, hex, separator]: [usize; 4],
    ) {
        let [tag, index, value, shift] = std::array::from_fn(|_| self.temp());
        self.ops(&[
            G(slot),
            K(255),
            I::I64And,
            S(tag),
            G(tag),
            G(tag),
            K(49),
            I::I64Sub,
            K(31),
            G(tag),
            K(64),
            I::I64Sub,
            K(16),
            I::I64LtU,
            I::Select,
            G(tag),
            K(15),
            I::I64LtU,
            I::Select,
            S(index),
            G(index),
            K(2),
            I::I64GtU,
            I::If(Block::Empty),
        ]);
        self.punctuation(cursor, b')');
        self.ops(&[G(index), K(3), I::I64Eq, I::If(Block::Empty)]);
        self.render_error(slot, cursor, table);
        self.ops(&[
            I::Else,
            G(index),
            K(14),
            I::I64Eq,
            I::If(Block::Empty),
            G(slot),
            K(8),
            I::I64ShrU,
            K((1 << 54) - 1),
            I::I64And,
            S(value),
        ]);
        self.render_radix(cursor, value, alphabet, 6);
        self.ops(&[
            I::Else,
            G(index),
            K(31),
            I::I64Eq,
            I::If(Block::Empty),
            G(slot),
            K(8),
            I::I64ShrU,
            S(value),
        ]);
        self.render_radix(cursor, value, hex, 4);
        self.prepend(cursor, 6);
        self.ops(&[
            P(separator as i32),
            P(6),
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
        ]);
        self.render_radix(cursor, tag, hex, 4);
        self.ops(&[
            I::Else,
            // U32, I32 and every object use major. Other small numbers
            // use the entire body. Odd numeric tags except Duration are signed.
            K(8),
            K(32),
            G(index),
            K(6),
            I::I64Sub,
            K(8),
            I::I64LtU,
            I::Select,
            S(shift),
            G(slot),
            G(shift),
            I::I64ShrS,
            G(slot),
            G(shift),
            I::I64ShrU,
            G(index),
            K(1),
            I::I64And,
            I::I32WrapI64,
            G(index),
            K(9),
            I::I64Ne,
            I::I32And,
            G(index),
            K(14),
            I::I64LtU,
            I::I32And,
            I::Select,
            S(value),
        ]);
        self.decimal(cursor, value, true);
        self.ops(&[I::End, I::End, I::End, I::End]);
        self.render_name(cursor, table, 0, index);
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/format.rs"]
mod tests;
