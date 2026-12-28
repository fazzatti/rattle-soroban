//! Unicode lookup in the emitted guest. The independent verifier continues
//! to use the pinned uncompressed tables. No lookup allocates a host object.
use super::super::unicode::Packed;
use super::*;
use I::{I32Const as P, I64Const as K, LocalGet as G, LocalSet as S};

#[cfg(test)]
#[path = "../../../tests/internal/property_masks.rs"]
mod tests;

// Every property access is a typed call in a method. Project only when
// the next two instructions consume that exact word with a constant AND.
// No other code can observe the intervening stack value. The AND itself
// remains in both the Wasm and the lifted method. A single raw, delayed
// or unknown use anywhere in the module forces the full shared table.
pub(super) fn observed(c: &Call, rest: &[Step]) -> u8 {
    let [Step::Call(n), Step::Call(and), ..] = rest else {
        return u8::MAX;
    };
    match (&n.op, &and.op) {
        (Op::Literal(value), Op::Arithmetic(op))
            if c.args == [Ty::U32]
                && c.ret == Ty::U32
                && n.args.is_empty()
                && n.ret == Ty::U32
                && op == "&"
                && and.args == [Ty::U32, Ty::U32]
                && and.ret == Ty::U32 =>
        {
            value.parse().unwrap_or(u8::MAX)
        }
        _ => u8::MAX,
    }
}

fn at(offset: usize) -> w::MemArg {
    w::MemArg {
        offset: offset as u64,
        align: 0,
        memory_index: 0,
    }
}

impl Body<'_> {
    pub(super) fn unicode(&mut self, table: Unicode) {
        let data = table.packed(self.layout.property_mask.unwrap_or(u8::MAX));
        let mapping = matches!(table, Unicode::Lower | Unicode::Upper);
        let ascii = self.intern_bytes(&data.ascii);
        let point = self.temp();
        self.ops(&[
            G(0),
            K(32),
            I::I64ShrU,
            S(point),
            G(point),
            K(128),
            I::I64LtU,
            I::If(Block::Result(I64)),
            G(point),
            I::I32WrapI64,
            I::I64Load8U(at(ascii)),
            I::Else,
            // The last transition begins a constant property or identity
            // mapping. This guard also keeps every directory access in range.
            G(point),
            K(i64::from(data.end)),
            I::I64GeU,
            I::If(Block::Result(I64)),
            if mapping {
                G(point)
            } else {
                K(i64::from(data.tail))
            },
            I::Else,
        ]);
        self.unicode_page(data, point);
        if mapping {
            self.unicode_case(data, point);
        }
        self.ops(&[I::End, I::End]);
        if mapping {
            // Expansions already returned. A simple mapping, including
            // ASCII, has one scalar in slot 0 and its length in slot 3.
            self.ops(&[
                G(1),
                K(3 << 32 | 4),
                I::I64Eq,
                I::I64ExtendI32U,
                G(1),
                K(4),
                I::I64Eq,
                I::Select,
            ]);
        }
        self.ops(&[K(32), I::I64Shl, K(4), I::I64Or]);
    }

    fn unicode_page(&mut self, data: &Packed, point: u32) {
        let groups = self.intern_bytes(&data.groups);
        let pages = self.intern_bytes(&data.pages);
        let bounds = self.intern_bytes(&data.bounds);
        let runs = self.intern_bytes(&data.runs);
        let pairs = self.intern_bytes(&data.pairs);
        let lo = self.temp();
        let hi = self.temp();
        let mid = self.temp();
        let target = self.temp();
        let bits = 16 - data.page_bits;
        let mask = (1 << bits) - 1;
        self.ops(&[
            // Both levels carry byte offsets. Groups are aligned to their
            // width, so OR with the within-group page index is addition.
            G(point),
            I::I32WrapI64,
            P((data.page_bits + data.group_bits) as i32),
            I::I32ShrU,
            I::I32Load8U(at(groups)),
            G(point),
            I::I32WrapI64,
            P(data.page_bits as i32),
            I::I32ShrU,
            P((1 << data.group_bits) - 1),
            I::I32And,
            I::I32Or,
            I::I32Load8U(at(pages)),
            I::I64Load32U(at(bounds)),
            S(mid),
            G(mid),
            K(65535),
            I::I64And,
            S(lo),
            G(mid),
            K(16),
            I::I64ShrU,
            S(hi),
            // A run word stores its page-relative start above its pair
            // index. Include every possible pair at the requested start.
            G(point),
            K((1 << data.page_bits) - 1),
            I::I64And,
            K(i64::from(bits)),
            I::I64Shl,
            K(mask),
            I::I64Or,
            S(target),
            // Each page starts at zero. Thus lo always identifies a
            // predecessor and the exclusive hi is never dereferenced.
            I::Block(Block::Empty),
            I::Loop(Block::Empty),
            G(hi),
            G(lo),
            I::I64Sub,
            K(1),
            I::I64LeU,
            I::BrIf(1),
            G(hi),
            G(lo),
            I::I64Add,
            K(1),
            I::I64ShrU,
            S(mid),
            G(mid),
            I::I32WrapI64,
            P(1),
            I::I32Shl,
            I::I64Load16U(at(runs)),
            G(target),
            I::I64LeU,
            I::If(Block::Empty),
            G(mid),
            S(lo),
            I::Else,
            G(mid),
            S(hi),
            I::End,
            I::Br(0),
            I::End,
            I::End,
            G(lo),
            I::I32WrapI64,
            P(1),
            I::I32Shl,
            I::I32Load16U(at(runs)),
            P(mask as i32),
            I::I32And,
            P(1),
            I::I32Shl,
            G(point),
            I::I32WrapI64,
            P(1),
            I::I32And,
            I::I32Or,
            I::I64Load8U(at(pairs)),
        ]);
    }

    fn unicode_case(&mut self, data: &Packed, point: u32) {
        let deltas = self.intern_bytes(&data.deltas);
        let extra = self.intern_bytes(&data.expansions);
        let code = self.temp();
        self.ops(&[
            S(code),
            G(code),
            K(128),
            I::I64GeU,
            I::If(Block::Empty),
            // Four u16 entries in slot order. Limit the index to this row
            // even though the frontend supplies a constant in 0..=3.
            G(code),
            I::I32WrapI64,
            P(127),
            I::I32And,
            P(3),
            I::I32Shl,
            G(1),
            K(32),
            I::I64ShrU,
            I::I32WrapI64,
            P(3),
            I::I32And,
            P(1),
            I::I32Shl,
            I::I32Or,
            I::I64Load16U(at(extra)),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
            I::Return,
            I::End,
            G(point),
            G(code),
            I::I32WrapI64,
            P(2),
            I::I32Shl,
            I::I64Load32S(at(deltas)),
            I::I64Add,
        ]);
    }
}
