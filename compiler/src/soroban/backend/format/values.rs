//! Capture every guest-relative Val in forward SDK order before making
//! any host Bytes. A fresh object handle is observable in Debug text.
//! Expanding the captured words backwards lets the scalar renderer write
//! directly into each chunk without allocating a Bytes per element.
use super::*;

const CHUNK: usize = 64;
const MAX_VAL: usize = 32;
const BLOCK: usize = CHUNK * (MAX_VAL + 6) + 8; // ", Ok(...)" and "Vec()"
const LEVELS: usize = u32::BITS as usize - CHUNK.ilog2() as usize;

// Include all malformed words. Error kinds occupy 24 bits (# and up to 8
// digits), codes use signed i32 (# and up to 11 characters). The longest
// named code is 14 characters. Also guard against future label changes.
const _: () = {
    let mut i = 0;
    while i < ScErrorType::VARIANTS_STR.len() {
        assert!(ScErrorType::VARIANTS_STR[i].len() <= 9);
        i += 1;
    }
    i = 0;
    while i < ScErrorCode::VARIANTS_STR.len() {
        assert!(ScErrorCode::VARIANTS_STR[i].len() <= 14);
        i += 1;
    }
    i = 0;
    while i < PREFIXES.len() {
        let suffix = match i {
            0..=2 => 0,
            3 => 9 + 2 + 14 + 1,
            4..=13 => 18 + 1,    // signed or unsigned 56-bit body
            14 => 9 + 1,         // short symbol
            15..=30 => 10 + 1,   // u32 object handle
            _ => 2 + 6 + 14 + 1, // two hex fields and ",body="
        };
        assert!(PREFIXES[i].len() + suffix <= MAX_VAL);
        i += 1;
    }
};

impl Body<'_> {
    // The relocated base follows all static data, shared scratch and
    // private linear buffers. The layout is one bounded chunk, the array
    // of binary carries, then n captured words. Grow only missing pages.
    fn reserve_vals(&mut self, length: u32, end: u32, after: u32) -> u32 {
        let start = self.temp();
        self.code.dynamic.push(self.code.ops.len());
        self.ops(&[
            K(0),
            K(BLOCK as i64),
            I::I64Add,
            T(end),
            K((8 * LEVELS) as i64),
            I::I64Add,
            T(start),
            G(length),
            K(u32::MAX.into()),
            I::I64GtU,
        ]);
        self.trap_if();
        self.ops(&[G(length), K(3), I::I64Shl, I::I64Add, S(after)]);
        self.reserve_scratch(after);
        start
    }

    // The byte-slice copy adapter and the formatter use this same
    // relocated region, each with no nested calls while it is live.
    pub(in crate::soroban::backend) fn reserve_scratch(&mut self, after: u32) {
        let pages = self.temp();
        self.ops(&[G(after), K(u32::MAX.into()), I::I64GtU]);
        self.trap_if();
        // Keep the one-past-end offset and rounded page count wide until
        // the Wasm32 and host u32 memory-range checks have passed.
        self.ops(&[
            G(after),
            K(65535),
            I::I64Add,
            K(16),
            I::I64ShrU,
            I::MemorySize(0),
            I::I64ExtendI32U,
            I::I64Sub,
            T(pages),
            K(0),
            I::I64GtS,
            I::If(Block::Empty),
            G(pages),
            I::I32WrapI64,
            I::MemoryGrow(0),
            P(-1),
            I::I32Eq,
        ]);
        self.trap_if();
        self.ops(&[I::End]);
    }

    fn capture_vals(&mut self, slot: u32, start: u32, length: u32) {
        self.ops(&[G(slot)]);
        for arg in [start, length] {
            self.ops(&[G(arg), K(32), I::I64Shl, K(4), I::I64Or]);
        }
        self.host("vec_unpack_to_linear_memory");
        self.ops(&[I::Drop]);
    }

    fn empty_list(&mut self, remaining: u32) {
        let empty = self.intern_bytes(b"Vec()");
        self.ops(&[
            G(remaining),
            I::I64Eqz,
            I::If(Block::Result(I64)),
            K(u32val(empty)),
            K(u32val(5)),
        ]);
        self.host("bytes_new_from_linear_memory");
        self.ops(&[I::Else]);
    }

    pub(in crate::soroban::backend) fn render_val_list(&mut self, slot: u32) {
        let [remaining, end, after] = std::array::from_fn(|_| self.temp());
        self.ops(&[G(slot)]);
        self.host("vec_len");
        self.ops(&[K(32), I::I64ShrU, S(remaining)]);
        self.empty_list(remaining);
        let start = self.reserve_vals(remaining, end, after);
        self.capture_vals(slot, start, remaining);
        self.render_capture(remaining, end, after);
        self.ops(&[I::End]);
    }

    // Each distinct checked decode produces exactly one argument-vector
    // handle. Preserve decode order, then pass the vectors to the shared
    // reader in *display* order, including every repeated occurrence.
    pub(super) fn render_auth_lists(&mut self, fields: &[DebugField]) {
        let mut checks = BTreeMap::new();
        for (i, field) in fields.iter().enumerate() {
            if let DebugField::Arguments { order, ty } = field {
                checks.insert(*order, (i as u32, ty));
            }
        }
        let mut handles = BTreeMap::new();
        for (order, (slot, ty)) in checks {
            handles.insert(order, self.capture_authorization(slot, ty));
        }
        for (i, field) in fields.iter().enumerate() {
            let slot = match field {
                DebugField::List => i as u32,
                DebugField::Arguments { order, .. } => handles[order],
            };
            self.ops(&[G(slot)]);
        }
        self.helper(&Call {
            op: Op::Render(Render::ValLists(fields.len())),
            args: vec![Ty::Vec(Box::new(Ty::Val)); fields.len()],
            ret: Ty::Vec(Box::new(Ty::Bytes)),
        });
    }

    // Cache the lengths in the ordinary, fixed-size adapter scratch.
    // The first pass consumes only U32Val results. In the second pass
    // every occurrence, even a repeated operand, gets a fresh set of
    // handles in placeholder order. Only then may we allocate objects.
    pub(super) fn render_val_lists(&mut self, fields: usize) {
        let table = self.imports.values(fields);
        let [n, sum, end, after, pos, offset] = std::array::from_fn(|_| self.temp());
        for i in 0..fields {
            // A checked Context::CreateContractHostFn has no argument
            // vector. Its private Void sentinel yields an unused fragment.
            self.ops(&[
                P((table + 8 * i) as i32),
                G(i as u32),
                K(2),
                I::I64Eq,
                I::If(Block::Result(I64)),
                K(0),
                I::Else,
                G(i as u32),
            ]);
            self.host("vec_len");
            self.ops(&[
                K(32),
                I::I64ShrU,
                I::End,
                T(n),
                I::I64Store(at(0)),
                G(sum),
                G(n),
                I::I64Add,
                S(sum),
            ]);
        }
        let start = self.reserve_vals(sum, end, after);
        self.ops(&[G(start), S(pos)]);
        for i in 0..fields {
            self.ops(&[
                P((table + 8 * i) as i32),
                I::I64Load(at(0)),
                T(n),
                I::I32WrapI64,
                I::If(Block::Empty),
            ]);
            self.capture_vals(i as u32, pos, n);
            self.ops(&[G(pos), G(n), K(3), I::I64Shl, I::I64Add, S(pos), I::End]);
        }
        // Keep the cursor, field boundaries, and raw memory offsets
        // private to this adapter. Reuse the table for finished Bytes.
        self.ops(&[
            G(start),
            S(pos),
            K(table as i64),
            S(offset),
            I::Loop(Block::Empty),
            G(offset),
            I::I32WrapI64,
            G(offset),
            I::I32WrapI64,
            I::I64Load(at(0)),
            S(n),
        ]);
        self.empty_list(n);
        self.ops(&[G(pos), G(n), K(3), I::I64Shl, I::I64Add, T(pos), S(after)]);
        self.render_capture(n, end, after);
        self.ops(&[
            I::End,
            I::I64Store(at(0)),
            G(offset),
            K(8),
            I::I64Add,
            T(offset),
            K((table + 8 * fields) as i64),
            I::I64LtU,
            I::BrIf(0),
            I::End,
            K(u32val(table)),
            K(u32val(fields)),
        ]);
        self.host("vec_new_from_linear_memory");
    }

    fn render_capture(&mut self, remaining: u32, end: u32, after: u32) {
        let tables = self.val_tables();
        let [count, total, cursor, size, word, piece, level, left] =
            std::array::from_fn(|_| self.temp());
        self.ops(&[
            K(0),
            S(count),
            K(0),
            S(total),
            I::Loop(Block::Empty),
            G(end),
            S(cursor),
            G(count),
            I::I64Eqz,
            I::If(Block::Empty),
        ]);
        self.punctuation(cursor, b')');
        self.ops(&[
            I::End,
            G(remaining),
            K(CHUNK as i64),
            G(remaining),
            K(CHUNK as i64),
            I::I64LtU,
            I::Select,
            S(size),
            I::Loop(Block::Empty),
            G(after),
            K(8),
            I::I64Sub,
            T(after),
            I::I32WrapI64,
            I::I64Load(at(0)),
            S(word),
        ]);
        self.punctuation(cursor, b')');
        self.prepend_val(word, cursor, tables);
        self.punctuation(cursor, b'(');
        self.prepend(cursor, 2);
        self.ops(&[
            K(u16::from_le_bytes(*b"Ok").into()),
            I::I64Store16(at(0)),
            G(remaining),
            K(1),
            I::I64Sub,
            T(remaining),
            I::I64Eqz,
            I::If(Block::Empty),
        ]);
        self.prepend(cursor, 4);
        self.ops(&[
            K(u32::from_le_bytes(*b"Vec(").into()),
            I::I64Store32(at(0)),
            I::Else,
        ]);
        self.comma(cursor);
        self.ops(&[
            I::End,
            G(size),
            K(1),
            I::I64Sub,
            T(size),
            I::I32WrapI64,
            I::BrIf(0),
            I::End,
            G(end),
            G(cursor),
            I::I64Sub,
            T(size),
            G(total),
            I::I64Add,
            T(total),
            K(u32::MAX.into()),
            I::I64GtU,
        ]);
        self.trap_if();
        for arg in [cursor, size] {
            self.ops(&[G(arg), K(32), I::I64Shl, K(4), I::I64Or]);
        }
        self.host("bytes_new_from_linear_memory");

        // Each occupied level stores a suffix of 2^level full chunks.
        // Merge equal runs, prepending the new piece. On the last chunk,
        // drain all occupied levels, even those beyond a vacant slot.
        self.ops(&[
            S(piece),
            G(end),
            S(level),
            G(count),
            S(left),
            I::Block(Block::Empty),
            I::Loop(Block::Empty),
            G(left),
            I::I64Eqz,
            I::BrIf(1),
            G(left),
            K(1),
            I::I64And,
            I::I64Eqz,
            I::If(Block::Empty),
            G(remaining),
            I::I32WrapI64,
            I::BrIf(2),
            I::Else,
            G(piece),
            G(level),
            I::I32WrapI64,
            I::I64Load(at(0)),
        ]);
        self.host("bytes_append");
        self.ops(&[
            S(piece),
            I::End,
            G(level),
            K(8),
            I::I64Add,
            S(level),
            G(left),
            K(1),
            I::I64ShrU,
            S(left),
            I::Br(0),
            I::End,
            I::End,
            G(remaining),
            I::I32WrapI64,
            I::If(Block::Empty),
            G(level),
            I::I32WrapI64,
            G(piece),
            I::I64Store(at(0)),
            G(count),
            K(1),
            I::I64Add,
            S(count),
            I::Br(1),
            I::End,
            I::End,
            G(piece),
        ]);
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/format_values.rs"]
mod tests;
