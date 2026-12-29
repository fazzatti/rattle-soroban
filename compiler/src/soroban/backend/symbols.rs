//! The SDK returns a small symbol for up to nine valid bytes. Symbol::new
//! falls back to the host constructor, including on invalid input. The
//! deprecated Symbol::short traps inside the guest on any failure.
use super::{adapters::u32val, *};
use I::{I64Const as K, LocalGet as G, LocalSet as S};

impl Body<'_> {
    pub(super) fn symbol_from_text(&mut self, short: bool) {
        // The constructor rejects the length before checking any byte.
        // One byte beyond the limit suffices even for an unbounded source.
        let limit: usize = if short { 9 } else { 32 };
        let address = self.imports.values((limit + 1).div_ceil(8));
        let length = self.temp();
        let cursor = self.temp();
        let payload = self.temp();
        let byte = self.temp();
        let digit = self.temp();

        self.ops(&[G(0)]);
        self.host("bytes_len");
        self.ops(&[S(length), G(length), K(u32val(limit)), I::I64GtU]);
        if short {
            self.trap_if();
        } else {
            self.ops(&[I::If(Block::Empty), K(u32val(limit + 1)), S(length), I::End]);
        }
        self.ops(&[G(0), K(u32val(0)), K(u32val(address)), G(length)]);
        self.host("bytes_copy_to_linear_memory");
        self.ops(&[I::Drop]);
        if !short {
            self.ops(&[G(length), K(u32val(9)), I::I64LeU, I::If(Block::Empty)]);
        }
        self.ops(&[
            // Success after zero or more digits returns the immediate
            // Val. A zero digit exits the loop and takes the failure path.
            I::Loop(Block::Empty),
            G(cursor),
            G(length),
            K(32),
            I::I64ShrU,
            I::I64Eq,
            I::If(Block::Empty),
            G(payload),
            K(8),
            I::I64Shl,
            K(14),
            I::I64Or,
            I::Return,
            I::End,
            G(cursor),
            I::I32WrapI64,
            I::I64Load8U(w::MemArg {
                offset: address as u64,
                align: 0,
                memory_index: 0,
            }),
            S(byte),
            G(byte),
            K(i64::from(b'_')),
            I::I64Eq,
            I::I64ExtendI32U,
            S(digit),
        ]);
        for (lo, hi, base) in [(b'0', b'9', 2), (b'A', b'Z', 12), (b'a', b'z', 38)] {
            self.ops(&[
                G(byte),
                K(i64::from(lo)),
                I::I64Sub,
                K(i64::from(hi - lo)),
                I::I64LeU,
                I::If(Block::Empty),
                G(byte),
                K(i64::from(lo) - base),
                I::I64Sub,
                S(digit),
                I::End,
            ]);
        }
        self.ops(&[
            G(payload),
            K(6),
            I::I64Shl,
            G(digit),
            I::I64Or,
            S(payload),
            G(cursor),
            K(1),
            I::I64Add,
            S(cursor),
            G(digit),
            K(0),
            I::I64Ne,
            G(cursor),
            K(9),
            I::I64LeU,
            I::I32And,
            I::BrIf(0),
            I::End,
        ]);
        if short {
            self.ops(&[I::Unreachable]);
        } else {
            self.ops(&[I::End, K(u32val(address)), G(length)]);
            self.host("symbol_new_from_linear_memory");
        }
    }
}
