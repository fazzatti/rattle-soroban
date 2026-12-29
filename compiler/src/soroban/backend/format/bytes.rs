//! Render a Bytes buffer without a per-element host round trip. Copy one
//! block and expand it backwards into the same scratch space. A decimal
//! byte needs at most five positions including the preceding comma.
use super::*;

const CHUNK: usize = 256;
const LEVELS: usize = u32::BITS as usize - CHUNK.ilog2() as usize;

impl Body<'_> {
    fn decimal_byte(&mut self, cursor: u32, value: u32, pairs: usize) {
        self.ops(&[G(value), K(10), I::I64LtU, I::If(Block::Empty)]);
        self.prepend(cursor, 1);
        self.ops(&[G(value), K(48), I::I64Add, I::I64Store8(at(0)), I::Else]);
        self.prepend(cursor, 2);
        self.ops(&[
            G(value),
            K(100),
            I::I64RemU,
            K(1),
            I::I64Shl,
            I::I32WrapI64,
            I::I64Load16U(at(pairs)),
            I::I64Store16(at(0)),
            G(value),
            K(100),
            I::I64GeU,
            I::If(Block::Empty),
        ]);
        self.prepend(cursor, 1);
        self.ops(&[
            G(value),
            K(100),
            I::I64DivU,
            K(48),
            I::I64Add,
            I::I64Store8(at(0)),
            I::End,
            I::End,
        ]);
        self.comma(cursor);
    }

    pub(super) fn render_bytes(&mut self, array: bool) {
        let pairs = self.intern_bytes(
            &(0..100)
                .flat_map(|n| [b'0' + n / 10, b'0' + n % 10])
                .collect::<Vec<_>>(),
        );
        let block = CHUNK * 5 + 8; // room for array punctuation and alignment
        let start = self.imports.values(block / 8 + LEVELS);
        let end = start + block;
        let [length, done, size, i, byte, cursor, total, count, piece, level, left] =
            std::array::from_fn(|_| self.temp());
        self.ops(&[G(0)]);
        self.host("bytes_len");
        self.ops(&[
            K(32),
            I::I64ShrU,
            S(length),
            I::Loop(Block::Empty),
            // done <= length. Keep both indices unboxed and wide until
            // passing a checked offset or count to the host.
            G(length),
            G(done),
            I::I64Sub,
            T(size),
            K(CHUNK as i64),
            G(size),
            K(CHUNK as i64),
            I::I64LtU,
            I::Select,
            S(size),
            K(end as i64),
            S(cursor),
        ]);
        if array {
            self.ops(&[
                G(done),
                G(size),
                I::I64Add,
                G(length),
                I::I64Eq,
                I::If(Block::Empty),
            ]);
            self.punctuation(cursor, b']');
            self.ops(&[I::End]);
        }
        self.ops(&[
            G(size),
            I::I32WrapI64,
            I::If(Block::Empty),
            G(0),
            G(done),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
            K(u32val(start)),
            G(size),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
        ]);
        self.host("bytes_copy_to_linear_memory");
        // At index i the unconsumed input occupies [start, start+i).
        // The new suffix starts at or above start + 5*i.
        self.ops(&[
            I::Drop,
            G(size),
            S(i),
            I::Loop(Block::Empty),
            G(i),
            K(1),
            I::I64Sub,
            T(i),
            I::I32WrapI64,
            I::I64Load8U(at(start)),
            S(byte),
        ]);
        self.decimal_byte(cursor, byte, pairs);
        self.ops(&[
            G(i),
            I::I32WrapI64,
            I::BrIf(0),
            I::End,
            // Drop the comma only before the first element.
            G(done),
            I::I64Eqz,
            I::If(Block::Empty),
            G(cursor),
            K(2),
            I::I64Add,
            S(cursor),
            I::End,
            I::End,
        ]);
        if array {
            self.ops(&[G(done), I::I64Eqz, I::If(Block::Empty)]);
            self.punctuation(cursor, b'[');
            self.ops(&[I::End]);
        }
        self.ops(&[
            G(done),
            G(size),
            I::I64Add,
            S(done),
            G(total),
            K(end as i64),
            G(cursor),
            I::I64Sub,
            I::I64Add,
            T(total),
            K(u32::MAX.into()),
            I::I64GtU,
        ]);
        self.trap_if();
        self.render_slice(cursor, end);

        // Host Bytes are immutable. Binary carries merge equal-size runs
        // instead of copying the whole prefix for every new block. Occupied
        // slots are exactly the set bits of count. A final partial block
        // drains all remaining runs, including those past an empty slot.
        self.ops(&[
            S(piece),
            K(end as i64),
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
            G(done),
            G(length),
            I::I64Ne,
            I::BrIf(2),
            I::Else,
            G(level),
            I::I32WrapI64,
            I::I64Load(at(0)),
            G(piece),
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
            G(done),
            G(length),
            I::I64Eq,
            I::If(Block::Empty),
            G(piece),
            I::Return,
            I::End,
            // Non-final chunks are full. Fewer than 2^24 full chunks
            // can precede the last one for any u32 byte length.
            G(level),
            I::I32WrapI64,
            G(piece),
            I::I64Store(at(0)),
            G(count),
            K(1),
            I::I64Add,
            S(count),
            I::Br(0),
            I::End,
            I::Unreachable,
        ]);
    }
}
