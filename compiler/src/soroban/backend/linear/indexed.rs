//! A private indexed load already traps for every out-of-bounds index.
//! The low half of its index word is saturated before the unsigned
//! comparison. If the load succeeds, index.high < descriptor.high, so
//! the earlier comparison against (descriptor.high, 4) must have passed.
//! No assumption about either low half is needed.
use super::*;

pub(in super::super) const PREFIX: usize = 7;

// Reconstruct the only guard we can erase, from the access that remains.
// In x[i] ^= y the arguments of put are prepared before the read. Permit
// that one repeated pure triple, never an arbitrary intervening operation.
fn guard(access: &[Step]) -> Option<[Step; PREFIX]> {
    let access = match access {
        [_, _, _, tail @ ..] if tail.len() == 4 && access[..3] == tail[..3] => tail,
        _ => access,
    };
    let [owner @ Step::Get(base), Step::Call(view), index, Step::Call(read)] = access else {
        return None;
    };
    match index {
        Step::Get(i) if i != base => {}
        Step::Call(Call {
            op: Op::Literal(k),
            args,
            ret: Ty::U32,
        }) if args.is_empty() && k.parse::<u32>().is_ok() => {}
        _ => return None,
    }
    let [Ty::Slice(t, _) | Ty::HeapVec(t) | Ty::HeapDeque(t) | Ty::HeapList(t) | Ty::BinaryHeap(t)] =
        view.args.as_slice()
    else {
        return None;
    };
    let (len, get) = match (&view.ret, &read.ret) {
        (Ty::Bytes, Ty::U32) if **t == Ty::U8 => ("bytes_len", "bytes_get"),
        (Ty::Vec(elem), ty) if elem == t && **t != Ty::U8 && ty == t.as_ref() => {
            ("vec_len", "vec_get")
        }
        _ => return None,
    };
    if view.op != Op::Representation
        || read.op != Op::Host(get.into())
        || read.args != [view.ret.clone(), Ty::U32]
    {
        return None;
    }
    let call = |op, args, ret| Step::Call(Call { op, args, ret });
    Some([
        index.clone(),
        owner.clone(),
        Step::Call(view.clone()),
        call(Op::Host(len.into()), vec![view.ret.clone()], Ty::U32),
        call(Op::Arithmetic("<".into()), vec![Ty::U32, Ty::U32], Ty::Bool),
        call(Op::Assert, vec![Ty::Bool], Ty::Void),
        Step::Drop,
    ])
}

impl Space {
    pub(in super::super) fn checked_read<'a>(&self, code: &'a [Step]) -> Option<&'a [Step]> {
        if !self.enabled || self.fixed || code.get(PREFIX - 1) != Some(&Step::Drop) {
            return None;
        }
        let (before, after) = code.split_at(PREFIX);
        let [_, Step::Call(view), _, fourth, ..] = after else {
            return None;
        };
        // A terminal SDK conversion materializes the object. Only an
        // ordinary identity view may lie between the guard and the read.
        let n = if matches!(fourth, Step::Get(_)) { 7 } else { 4 };
        let access = after.get(..n)?;
        (before == guard(access)? && !self.buffered(view)).then_some(access)
    }
}

// The marker follows the entire access. All retained instructions,
// including renames, literal spellings and typed adapters, have already
// been checked and lifted. Derive even the owner and index from them.
pub(in super::super) fn restore(code: &mut Code, width: usize) -> Res<()> {
    let at = code
        .len()
        .checked_sub(width)
        .ok_or("missing indexed operands")?;
    let prefix = guard(&code[at..]).ok_or("expected a checked private index access")?;
    code.splice(at..at, prefix);
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/internal/checked_index.rs"]
mod tests;
