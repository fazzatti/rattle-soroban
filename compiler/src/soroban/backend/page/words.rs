//! Keep a few private words in globals when every writer has a fixed
//! destination. Dynamic readers still use the original byte addresses.
use super::*;

mod rows;
pub(in super::super) use rows::mixed;

const MAX_WORDS: usize = 12;

#[derive(Default)]
pub(in super::super) struct Sites {
    // Adapter -> (physical call count, unique byte offset and word count).
    writers: BTreeMap<usize, (usize, Option<(usize, usize)>)>,
}

impl Sites {
    pub(in super::super) fn new(spaces: &[linear::Space]) -> Option<Self> {
        let bytes = spaces.iter().map(linear::Space::bytes).max()?;
        ((8..=MAX_WORDS * 8).contains(&bytes)
            && spaces
                .iter()
                .all(|s| s.inputs.is_empty() && !s.observes_handles))
        .then(Self::default)
    }
    pub(in super::super) fn record(&mut self, id: usize, space: &linear::Space, at: usize) {
        let site = space.allocation(at);
        let (count, common) = self.writers.entry(id).or_insert((0, site));
        *count += 1;
        if *common != site {
            *common = None;
        }
    }
}

enum Access {
    Set(u32),
    Read { offset: i64, byte: bool },
}

fn access(layout: &Layout, id: usize, op: &I<'_>, size: usize) -> Option<Access> {
    // These adapters write each word exactly at hidden pointer + offset.
    // Slices are views of those same slots. They advance in strides of 8.
    let writer = match &layout.helpers[id] {
        Helper::Endian(pair) => pair.writes(),
        Helper::Buffer(c) => match &c.op {
            Op::Data(_) | Op::Pack(_) | Op::Bits(BitOp::EncodeLe) => true,
            Op::Field(_) | Op::Bits(BitOp::DecodeLe) => false,
            Op::Host(name) if name == "bytes_get" => false,
            _ => return None,
        },
        _ => return None,
    };
    match op {
        I::I64Store(arg) if writer && arg.memory_index == 0 && arg.offset.is_multiple_of(8) => {
            let &(count, site) = layout.word_sites.as_ref()?.writers.get(&id)?;
            let (start, n) = site?;
            let end = start.checked_add(n.checked_mul(8)?)?;
            (count == layout.uses[id]
                && start.is_multiple_of(8)
                && end <= size
                && arg.offset < (n * 8) as u64)
                .then(|| Access::Set(((start + arg.offset as usize) / 8) as u32))
        }
        I::I64Load(arg) | I::I64Load8U(arg) if !writer => {
            // The byte codec reads the low payload byte of a U32Val.
            let byte = matches!(op, I::I64Load8U(_));
            let offset = arg.offset.checked_sub(if byte { 4 } else { 0 })?;
            (arg.memory_index == 0 && offset.is_multiple_of(8) && offset < size as u64).then_some(
                Access::Read {
                    offset: offset as i64,
                    byte,
                },
            )
        }
        _ => None,
    }
}

fn dispatch(words: usize) -> Adapter {
    // Zero-extend the low half before adding the constant offset. The
    // resulting word index fits in i32. Bad alignment and bounds trap.
    let mut ops = vec![G(0), K(7), I::I64And, I::I64Eqz, I::If(Block::Empty)];
    for _ in 0..words {
        ops.push(I::Block(Block::Empty));
    }
    ops.extend([
        G(0),
        K(3),
        I::I64ShrU,
        I::I32WrapI64,
        I::BrTable((0..words as u32).collect::<Vec<_>>().into(), words as u32),
    ]);
    for i in 0..words as u32 {
        ops.extend([I::End, I::GlobalGet(i), I::Return]);
    }
    ops.extend([I::End, I::Unreachable]);
    Adapter {
        ops,
        ..Adapter::default()
    }
}

pub(in super::super) fn private_words(
    pool: &Pool,
    layout: &mut Layout,
    bodies: &mut Vec<Adapter>,
    roots: &[Dependencies<'_>],
    size: usize,
) {
    if layout.word_sites.is_none()
        || !(8..=MAX_WORDS * 8).contains(&size)
        || !size.is_multiple_of(8)
        || !pool.hosts.is_empty()
        || !pool.data.is_empty()
        || !layout.globals.is_empty()
        || roots.iter().any(|r| r.direct_load)
    {
        return;
    }
    // Validate all operations before touching any adapter or relocation.
    let mut edits = BTreeMap::<usize, BTreeMap<usize, Access>>::new();
    for (i, body) in bodies.iter().enumerate() {
        if !body.dynamic.is_empty() {
            return;
        }
        for (pc, op) in body.ops.iter().enumerate() {
            if matches!(op, I::MemoryGrow(_) | I::MemorySize(_)) {
                return;
            }
            if touches(pool, body, false, pc) {
                let Some(change) = access(layout, i, op, size) else {
                    return;
                };
                edits.entry(i).or_default().insert(pc, change);
            }
        }
    }
    if edits.is_empty() {
        return;
    }
    let words = size / 8;
    layout.globals.resize(words, 0);
    for (i, mut ops) in edits {
        let body = &mut bodies[i];
        let mut checks = std::mem::take(&mut body.checks).into_iter().peekable();
        for (pc, op) in std::mem::take(&mut body.ops).into_iter().enumerate() {
            if let Some((_, id)) = checks.next_if(|&(pos, _)| pos == pc) {
                body.checks.push((body.ops.len(), id));
            }
            match ops.remove(&pc) {
                Some(Access::Set(slot)) => {
                    // Consume both the stored value and the old i32 address.
                    body.ops.extend([I::GlobalSet(slot), I::Drop]);
                }
                Some(Access::Read { offset, byte }) => {
                    body.ops.push(I::I64ExtendI32U);
                    if offset != 0 {
                        body.ops.extend([K(offset), I::I64Add]);
                    }
                    let id = layout.intern(Helper::ScratchRead);
                    body.checks.push((body.ops.len(), id));
                    body.ops.push(I::Call(id));
                    if byte {
                        body.ops.extend([K(32), I::I64ShrU, K(255), I::I64And]);
                    }
                }
                None => body.ops.push(op),
            }
        }
    }
    if layout.helpers.len() > bodies.len() {
        bodies.push(dispatch(words));
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/scratch_words.rs"]
mod tests;
