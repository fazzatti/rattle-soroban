//! A small Rust BTreeMap or BTreeSet can live in a sorted run of private
//! (key, value) words. Bound the linear search at compile time. A mutation
//! creates a new immutable snapshot, including when replacing a value.
use super::*;

fn scalar(t: &Ty) -> bool {
    matches!(t, Ty::Bool | Ty::I32 | Ty::U32)
}

pub(super) fn tree(t: &Ty) -> bool {
    t.tree_parts()
        .is_some_and(|(k, v)| scalar(k) && v.is_none_or(scalar))
}

pub(super) fn view(c: &Call) -> bool {
    let [source] = c.args.as_slice() else {
        return false;
    };
    (tree(source) && source.tree_repr() == c.ret) || (tree(&c.ret) && c.ret.tree_repr() == *source)
}

fn after_operand(code: &[Step]) -> Option<&[Step]> {
    let (arg, rest) = code.split_first()?;
    if !matches!(arg, Step::Get(_))
        && !matches!(arg, Step::Call(c) if matches!(c.op, Op::Literal(_)) && c.args.is_empty() && scalar(&c.ret))
    {
        return None;
    }
    if let [Step::Call(c), tail @ ..] = rest {
        if c.op == Op::IntCast && c.args.len() == 1 && scalar(&c.args[0]) && scalar(&c.ret) {
            return Some(tail);
        }
    }
    Some(rest)
}

// Reject other Map producers, even if a method also has an unrelated tree.
// A local edit is immediately retyped, or is the base of another
// literal insertion. In the latter case, exactly two single-word
// producers must precede the next put, which is checked in turn.
// SDK maps are not permitted parameters, results or intermediate locals.
pub(super) fn closed(c: &Call, rest: &[Step]) -> bool {
    if !c
        .args
        .iter()
        .chain([&c.ret])
        .any(|t| matches!(t, Ty::Map(..) | Ty::HeapMap(..) | Ty::HeapSet(..)))
    {
        return true;
    }
    if c.op == Op::Representation {
        return view(c);
    }
    if !matches!(&c.op, Op::Host(name) if name.starts_with("map_")) {
        return false;
    }
    if !matches!(c.ret, Ty::Map(..)) {
        return true;
    }
    if let Some(Step::Call(v)) = rest.first() {
        if v.op == Op::Representation {
            return v.args == std::slice::from_ref(&c.ret) && tree(&v.ret) && view(v);
        }
    }
    matches!(after_operand(rest).and_then(after_operand), Some([Step::Call(put), ..])
        if matches!(&put.op, Op::Host(name) if name == "map_put")
            && put.args.first() == Some(&c.ret) && put.ret == c.ret)
}

// Both the static capacity and the runtime descriptor count *words*.
// A set stores a true value for each key, just as in the logical IR.
pub(super) fn size(name: &str, c: &Call, args: &[usize]) -> Option<usize> {
    let map = c.args.first().unwrap_or(&c.ret);
    let Ty::Map(k, v) = map else { return None };
    if !scalar(k) || !scalar(v) {
        return None;
    }
    let n = match (name, c.args.as_slice()) {
        ("map_new", []) => 0,
        ("map_len", [_]) if c.ret == Ty::U32 => 0,
        ("map_has", [_, key]) if key == &**k && c.ret == Ty::Bool => 0,
        ("map_get", [_, key]) if key == &**k && c.ret == **v => 0,
        ("map_key_by_pos", [_, Ty::U32]) if c.ret == **k => 0,
        ("map_val_by_pos", [_, Ty::U32]) if c.ret == **v => 0,
        ("map_put", [_, key, val]) if key == &**k && val == &**v && c.ret == *map => {
            args[0].checked_add(2)?
        }
        ("map_del", [_, key]) if key == &**k && c.ret == *map => args[0].saturating_sub(2),
        _ => return None,
    };
    (n <= 32).then_some(n)
}

impl Body<'_> {
    // Unwrap the byte address of the first word of a pair. The index is
    // an untagged even word offset bounded by the snapshot's length.
    fn tree_address(&mut self, base: u32, index: u32) {
        self.ops(&[G(base), G(index), K(3), I::I64Shl, I::I64Add, I::I32WrapI64]);
    }

    fn tree_find(&mut self, signed: bool) -> (u32, u32) {
        let (pos, found, current) = (self.temp(), self.temp(), self.temp());
        self.ops(&[
            K(0),
            S(pos),
            K(0),
            S(found),
            I::Block(Block::Empty),
            I::Loop(Block::Empty),
            G(pos),
        ]);
        self.length(0);
        self.ops(&[I::I64GeU, I::BrIf(1)]);
        self.tree_address(0, pos);
        // The key type is homogeneous. i32 values occupy the high half,
        // so the signed comparison orders negatives before zero. The
        // tag is identical for all keys apart from the two Bool values.
        self.ops(&[
            I::I64Load(WORD),
            I::LocalTee(current),
            G(1),
            if signed { I::I64GeS } else { I::I64GeU },
            I::If(Block::Empty),
            G(current),
            G(1),
            I::I64Eq,
            I::I64ExtendI32U,
            S(found),
            I::Br(2),
            I::End,
            G(pos),
            K(2),
            I::I64Add,
            S(pos),
            I::Br(0),
            I::End,
            I::End,
        ]);
        (pos, found)
    }

    fn tree_change(&mut self, ptr: u32, pos: u32, found: u32, put: bool) {
        // Replace or remove a present pair. A missing insertion skips
        // no source words and increases the required capacity by two.
        let tail = self.temp();
        self.ops(&[G(pos), G(found), K(1), I::I64Shl, I::I64Add, S(tail)]);
        self.length(0);
        self.ops(&[G(tail), I::I64Sub, G(pos), I::I64Add]);
        if put {
            self.ops(&[K(2), I::I64Add]);
        }
        let n = self.checked_size(ptr);
        self.start(ptr);
        self.start(0);
        self.ops(&[G(pos)]);
        self.copy_run();
        if put {
            self.tree_address(ptr, pos);
            self.ops(&[G(1), I::I64Store(WORD)]);
            self.tree_address(ptr, pos);
            self.ops(&[G(2), I::I64Store(w::MemArg { offset: 8, ..WORD })]);
        }
        self.tree_address(ptr, pos);
        if put {
            self.ops(&[I::I32Const(16), I::I32Add]);
        }
        self.tree_address(0, tail);
        self.length(0);
        self.ops(&[G(tail), I::I64Sub]);
        self.copy_run();
        self.descriptor(ptr, n);
    }

    pub(super) fn ordered(&mut self, name: &str, c: &Call, ptr: u32) {
        match name {
            "map_new" => self.ops(&[K(0)]),
            "map_len" => {
                self.ops(&[
                    G(0),
                    K(1),
                    I::I64ShrU,
                    K(!0xffff_ffff),
                    I::I64And,
                    K(4),
                    I::I64Or,
                ]);
            }
            "map_key_by_pos" | "map_val_by_pos" => {
                let pos = self.temp();
                self.length(1);
                self.ops(&[K(1), I::I64Shl, I::LocalTee(pos)]);
                self.length(0);
                self.ops(&[I::I64GeU]);
                self.trap_if();
                self.tree_address(0, pos);
                let offset = if name == "map_val_by_pos" { 8 } else { 0 };
                self.ops(&[I::I64Load(w::MemArg { offset, ..WORD })]);
            }
            _ => {
                let signed = matches!(&c.args[0], Ty::Map(k, _) if **k == Ty::I32);
                let (pos, found) = self.tree_find(signed);
                if name == "map_has" {
                    self.ops(&[G(found)]);
                    return;
                }
                if name != "map_put" {
                    self.ops(&[G(found), I::I64Eqz]);
                    self.trap_if();
                }
                if name == "map_get" {
                    self.tree_address(0, pos);
                    self.ops(&[I::I64Load(w::MemArg { offset: 8, ..WORD })]);
                } else {
                    self.tree_change(ptr, pos, found, name == "map_put");
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/ordered.rs"]
mod tests;
