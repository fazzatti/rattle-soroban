//! Materialize bounded private byte buffers only on the way out of a
//! method. Source calls and their types are unchanged for replay.
use super::*;

pub(super) fn view(c: &Call) -> bool {
    match (&c.op, c.args.as_slice(), &c.ret) {
        (Op::Representation, [Ty::HeapVec(t) | Ty::Slice(t, _)], Ty::Bytes) => **t == Ty::U8,
        (Op::Representation, [Ty::Array(t, width)], Ty::BytesN(n)) => **t == Ty::U8 && width == n,
        (Op::Representation, [Ty::Array(t, 1..=8192)], Ty::Vec(elem)) => t == elem,
        _ => false,
    }
}

// Edits also reinterpret the private vector or array as SDK bytes.
// Only a unique block-final occurrence can be a return conversion. Scan
// the original loop bodies as well as both sides of a branch before the
// planner considers expansion or shared loop instructions.
pub(super) fn nested(code: &[Step], output: &Call) -> bool {
    let ends = |body: &Code| {
        matches!(body.last(), Some(Step::Call(c)) if c == output) || nested(body, output)
    };
    code.iter().any(|s| match s {
        Step::Block(body) => ends(body),
        Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => ends(a) || ends(b),
        _ => false,
    })
}

impl Space {
    pub(in super::super) fn helper_at(&self, c: &Call, last: bool) -> Helper {
        if !last && view(c) {
            // Representation is an identity here. In particular, do not
            // compact the live snapshot while a later edit can read it.
            return Helper::Typed(c.clone());
        }
        self.helper(c)
    }
}

// The final pack may take descriptors and immediate words only. Limit
// code growth from the copy loops. An intermediate tuple carrying a
// Bytes field fails the ordinary planner's local type/escape checks.
pub(super) fn tuple(c: &Call) -> bool {
    matches!((&c.op, &c.ret, c.args.as_slice()),
        (Op::Pack(keys), Ty::Tuple(ts), [Ty::Bytes | Ty::BytesN(_), _, ..])
        if keys.is_empty() && *ts == c.args && ts.len() <= 4
            && ts.iter().all(|t| matches!(t, Ty::Bytes | Ty::BytesN(_) | Ty::Bool | Ty::I32 | Ty::U32)))
}

impl Body<'_> {
    pub(super) fn output_byte_tuple(&mut self, c: &Call, scratch: u32) {
        for (i, t) in c.args.iter().enumerate() {
            let src = i as u32;
            if matches!(t, Ty::Bytes | Ty::BytesN(_)) {
                if let Ty::BytesN(n) = t {
                    self.exact_byte_length(src, *n);
                }
                // Capacity is in words, the live length counts bytes.
                // Other fields can be identical or overlapping snapshots.
                self.length(src);
                self.length(scratch);
                self.ops(&[K(3), I::I64Shl, I::I64GtU]);
                self.trap_if();
                self.output_bytes(src, scratch);
            } else {
                self.ops(&[G(src)]);
            }
        }
        self.invoke(Helper::Vector(c.args.len()));
    }

    pub(super) fn exact_byte_length(&mut self, src: u32, n: u32) {
        self.length(src);
        self.ops(&[K(i64::from(n)), I::I64Ne]);
        self.trap_if();
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/terminal_bytes.rs"]
mod tests;
