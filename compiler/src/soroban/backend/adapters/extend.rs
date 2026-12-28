//! Copy the live prefix of a local Rust slice into an SDK Vec. Each
//! source word is already in SDK form. Only the source is read, so a
//! heterogeneous destination can still be extended without decoding it.
use super::*;

impl Body<'_> {
    pub(super) fn extend_slice(&mut self) {
        // The host returns a tagged u32. Keeping the cursor tagged lets
        // vec_get use it directly. Increment only while cursor < length,
        // so even a length of u32::MAX cannot wrap the cursor.
        let length = self.temp();
        let cursor = self.temp();
        self.ops(&[G(1)]);
        self.host("vec_len");
        self.ops(&[
            S(length),
            K(u32val(0)),
            S(cursor),
            I::Loop(Block::Empty),
            G(cursor),
            G(length),
            I::I64LtU,
            I::If(Block::Empty),
            G(0),
            G(1),
            G(cursor),
        ]);
        self.host("vec_get");
        self.host("vec_push_back");
        // Thread the returned handle into the next iteration. A failed
        // push aborts here, and a zero-trip loop returns the original word.
        self.ops(&[
            S(0),
            G(cursor),
            K(1i64 << 32),
            I::I64Add,
            S(cursor),
            I::Br(1),
            I::End,
            I::End,
            G(0),
        ]);
    }
}
