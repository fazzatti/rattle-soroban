//! Remove private temporaries that only carry a value to their
//! immediately adjacent reader. A branch target in Wasm is a structured
//! delimiter, so execution can never enter between the two instructions.
use super::*;

impl Adapter {
    pub(super) fn trim(&mut self, argc: usize) {
        use I::{LocalGet as Get, LocalSet as Set, LocalTee as Tee, Nop};
        let mut reads = vec![0usize; argc + self.locals as usize];
        for op in &self.ops {
            if let Get(slot) = op {
                reads[*slot as usize] += 1;
            }
        }
        for i in 1..self.ops.len() {
            // Select and if consume an i32. Neither extension changes
            // the low half, so an immediate wrap restores the input.
            if matches!(self.ops[i - 1], I::I64ExtendI32U | I::I64ExtendI32S)
                && matches!(self.ops[i], I::I32WrapI64)
            {
                self.ops[i - 1] = Nop;
                self.ops[i] = Nop;
            }
            if let (Set(a), Get(b)) = (&self.ops[i - 1], &self.ops[i]) {
                if a == b && reads[*a as usize] == 1 {
                    reads[*a as usize] = 0;
                    self.ops[i - 1] = Nop;
                    self.ops[i] = Nop;
                }
            }
        }
        // Argument numbers are fixed by the ABI. Any remaining assignment
        // to a dead slot must still evaluate and consume its right hand side.
        let mut next = argc as u32;
        let mut map = vec![None; reads.len()];
        for (i, count) in reads.into_iter().enumerate() {
            if count != 0 {
                map[i] = Some(if i < argc {
                    i as u32
                } else {
                    next += 1;
                    next - 1
                });
            }
        }
        self.locals = next - argc as u32;
        for op in &mut self.ops {
            match op {
                Get(s) => *s = map[*s as usize].unwrap(),
                Set(s) => *op = map[*s as usize].map_or(I::Drop, Set),
                Tee(s) => *op = map[*s as usize].map_or(Nop, Tee),
                _ => {}
            }
        }

        // Preserve both kinds of relocation. Neither a helper call nor
        // a scratch-memory constant can have been erased above.
        let mut write = 0;
        let mut calls = self.checks.iter_mut().peekable();
        let mut addresses = self.dynamic.iter_mut().peekable();
        for i in 0..self.ops.len() {
            if !matches!(self.ops[i], Nop) {
                if let Some((pos, _)) = calls.next_if(|(pos, _)| *pos == i) {
                    *pos = write;
                }
                if let Some(pos) = addresses.next_if(|pos| **pos == i) {
                    *pos = write;
                }
                self.ops.swap(i, write);
                write += 1;
            }
        }
        self.ops.truncate(write);
    }
}
