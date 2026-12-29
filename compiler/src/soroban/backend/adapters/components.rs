//! The SDK implements unary minus on fixed buffers by leaving the prefix
//! intact and replacing each nonzero component by its complement relative
//! to the published field bound. An out-of-range component traps. Keep
//! the entire operation local between two fixed-size memory transfers.
use super::*;
use I::{I32Const as P, LocalTee as T};

fn at(offset: usize) -> w::MemArg {
    w::MemArg {
        memory_index: 0,
        align: 0,
        offset: offset as u64,
    }
}

impl Body<'_> {
    pub(super) fn sdk_negative(&mut self, kind: Wrapper) {
        let (prefix, parts, bound) = kind.layout().unwrap();
        let n = prefix + parts * bound.len();
        let start = self.imports.values(n / 8);
        let modulus = self.intern_bytes(bound);
        self.ops(&[G(0), K(u32val(0)), K(u32val(start)), K(u32val(n))]);
        self.host("bytes_copy_to_linear_memory");
        self.ops(&[I::Drop]);
        for i in 0..parts {
            self.complement(start + prefix + i * bound.len(), modulus, bound.len());
        }
        self.ops(&[K(u32val(start)), K(u32val(n))]);
        self.host("bytes_new_from_linear_memory");
    }

    fn is_zero(&mut self, start: usize, len: usize) {
        for i in (0..len).step_by(8) {
            self.ops(&[P(0), I::I64Load(at(start + i))]);
            if i > 0 {
                self.ops(&[I::I64Or]);
            }
        }
        self.ops(&[I::I64Eqz]);
    }

    fn complement(&mut self, start: usize, bound: usize, len: usize) {
        let i = self.temp();
        let borrow = self.temp();
        let diff = self.temp();
        self.is_zero(start, len);
        self.ops(&[
            I::I32Eqz,
            I::If(Block::Empty),
            K(0),
            S(borrow),
            K(len as i64),
            S(i),
            I::Loop(Block::Empty),
            G(i),
            K(1),
            I::I64Sub,
            T(i),
            I::I32WrapI64,
            G(i),
            I::I32WrapI64,
            I::I64Load8U(at(bound)),
            G(i),
            I::I32WrapI64,
            I::I64Load8U(at(start)),
            I::I64Sub,
            G(borrow),
            I::I64Sub,
            T(diff),
            I::I64Store8(at(start)),
            // Each difference lies in [-256,255]. Its sign bit is the
            // incoming borrow for the next more significant byte.
            G(diff),
            K(63),
            I::I64ShrU,
            S(borrow),
            G(i),
            I::I32WrapI64,
            I::BrIf(0),
            I::End,
            G(borrow),
            I::I32WrapI64,
        ]);
        self.trap_if();
        self.is_zero(start, len);
        self.trap_if();
        self.ops(&[I::End]);
    }
}
