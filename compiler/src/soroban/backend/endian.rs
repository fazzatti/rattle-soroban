//! Fuse a byte swap into an adjacent private byte-array conversion.
//! Only the byte offsets change. The logical operations are retained in
//! order for replay, including the primitive widths and signedness.
use super::*;

#[derive(Clone, PartialEq)]
pub(super) struct Pair {
    first: Call,
    second: Call,
}

impl Pair {
    pub(super) fn writes(&self) -> bool {
        self.second.op == Op::Bits(BitOp::EncodeLe)
    }

    pub(super) fn codec(&self) -> &Call {
        if self.writes() {
            &self.second
        } else {
            &self.first
        }
    }

    // The adapter carries the same hidden address as the original
    // encoder. A decoder has no destination and may use a local frame.
    pub(super) fn restore(&self, code: &mut Code, address: bool, predicate: bool) -> Res<&Call> {
        if predicate || address != self.writes() {
            return Err("incorrect private byte-order adapter site".into());
        }
        code.push(Step::Call(self.first.clone()));
        Ok(&self.second)
    }
}

// Use the same storage decision as the ordinary adapter. A host bytes
// handle or a differently sized BytesN must never become a descriptor.
fn primitive<'a>(c: &'a Call, space: &linear::Space) -> Option<&'a Ty> {
    let (ty, n) = match (&c.op, c.args.as_slice(), &c.ret) {
        (Op::Bits(BitOp::EncodeLe), [t], Ty::BytesN(n))
        | (Op::Bits(BitOp::DecodeLe), [Ty::BytesN(n)], t) => (t, *n),
        _ => return None,
    };
    (matches!((ty, n), (Ty::U16 | Ty::I16, 2) | (Ty::U32 | Ty::I32, 4)) && space.buffered(c))
        .then_some(ty)
}

fn adjacent<'a>(steps: &'a [Step], space: &linear::Space) -> Option<(&'a Call, &'a Call)> {
    let [Step::Call(a), Step::Call(b), ..] = steps else {
        return None;
    };
    let (swap, codec) = match (&a.op, &b.op) {
        (Op::Bits(BitOp::SwapBytes), Op::Bits(BitOp::EncodeLe)) => (a, b),
        (Op::Bits(BitOp::DecodeLe), Op::Bits(BitOp::SwapBytes)) => (b, a),
        _ => return None,
    };
    let ty = primitive(codec, space)?;
    (&swap.ret == ty && swap.args == std::slice::from_ref(ty)).then_some((a, b))
}

#[derive(Default)]
pub(super) struct Plan {
    // Stores of a given width share a body across signedness. Loads
    // restore the primitive's tag and, for i16, sign-extend the payload.
    native_writes: BTreeSet<u32>,
    native_reads: BTreeSet<Ty>,
    remaining_swaps: BTreeSet<Ty>,
}

impl Plan {
    pub(super) fn new(program: &Program, spaces: &[linear::Space]) -> Self {
        let mut plan = Self::default();
        let mut writes = BTreeSet::new();
        for (method, space) in program.methods.iter().zip(spaces) {
            plan.scan(&method.code, space, &mut writes);
        }
        for ty in writes {
            if plan.keep_write(&ty) {
                plan.remaining_swaps.insert(ty);
            }
        }
        plan
    }

    fn scan(&mut self, mut code: &[Step], space: &linear::Space, writes: &mut BTreeSet<Ty>) {
        while let Some((step, rest)) = code.split_first() {
            // Consume the left pair first, just as in lowering. In
            // decode/swap/encode the last operation remains a native store.
            if let Some((a, b)) = adjacent(code, space) {
                if b.op == Op::Bits(BitOp::EncodeLe) {
                    writes.insert(a.ret.clone());
                }
                code = &rest[1..];
                continue;
            }
            match step {
                Step::Call(c) if c.op == Op::Bits(BitOp::SwapBytes) => {
                    self.remaining_swaps.insert(c.ret.clone());
                }
                Step::Call(c) => {
                    if let Some(t) = primitive(c, space) {
                        if c.op == Op::Bits(BitOp::EncodeLe) {
                            self.native_writes.insert(t.integer().unwrap().0);
                        } else {
                            self.native_reads.insert(t.clone());
                        }
                    }
                }
                Step::Block(body) => self.scan(body, space, writes),
                Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                    self.scan(a, space, writes);
                    self.scan(b, space, writes);
                }
                _ => {}
            }
            code = rest;
        }
    }

    fn keep_write(&self, ty: &Ty) -> bool {
        self.native_writes.contains(&ty.integer().unwrap().0)
    }

    pub(super) fn pair(&self, code: &[Step], space: &linear::Space) -> Option<Box<Pair>> {
        let (a, b) = adjacent(code, space)?;
        // Avoid duplicating the larger store adapter. The compact
        // reverse load can replace an otherwise unused swap, but keep
        // sharing the native load if both bodies must remain anyway.
        let keep = if b.op == Op::Bits(BitOp::EncodeLe) {
            self.keep_write(&a.ret)
        } else {
            self.native_reads.contains(&b.ret) && self.remaining_swaps.contains(&b.ret)
        };
        if keep {
            return None;
        }
        Some(Box::new(Pair {
            first: a.clone(),
            second: b.clone(),
        }))
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/endian.rs"]
mod tests;
