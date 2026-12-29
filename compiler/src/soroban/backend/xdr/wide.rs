//! A boxed 256-bit operand can otherwise bring in four separate host
//! accessors for each sign, charged even on calls that use small values.
//! The reader is shared with narrower integers in the same module.
use super::*;
use crate::soroban::backend::integers::accessors;

pub(in crate::soroban::backend) fn eligible(
    program: &Program,
    pool: &Pool,
    layout: &Layout,
    adapters: &[Adapter],
    spaces: &[linear::Space],
    total: usize,
) -> bool {
    // Reserve both slots before the compiler's existing tuple and literal
    // buffers. Lightweight forwarding has no private bytes. Checked
    // record arguments and flat tuple reads use frame-relative addresses
    // after the prefix. Keep other private layouts on the ordinary path.
    if total > 1024 - WIDE_BUFFER
        || !pool.hosts.contains(&"vec_new_from_linear_memory")
        || spaces.len() != program.methods.len()
        || spaces.iter().any(|s| {
            s.observes_handles
                || !s.inputs.is_empty()
                || (s.bytes() != 0 && !s.relocatable_arguments() && !s.relocatable_tuple_reads())
        })
        || layout.helpers.len() != adapters.len()
    {
        return false;
    }
    let mut reads = BTreeSet::new();
    let mut wide = BTreeSet::new();
    for (helper, body) in layout.helpers.iter().zip(adapters) {
        if !body.dynamic.is_empty()
            || (matches!(helper, Helper::Buffer(c) if !matches!(c.op, Op::Check | Op::Field(_))
                && !linear::Space::storage_tuple(c))
                && (!body.checks.is_empty() || !matches!(body.ops.as_slice(), [I::LocalGet(0)])))
            || matches!(
                helper,
                Helper::Window(_) | Helper::ArrayInput | Helper::ScratchRead
            )
            || matches!(helper, Helper::Typed(Call { op: Op::Host(name) | Op::ExplicitHost(name), .. })
                if name.contains("linear_memory"))
        {
            return false;
        }
        for (pc, op) in body.ops.iter().enumerate() {
            let I::Call(id) = op else { continue };
            if body.checks.binary_search_by_key(&pc, |&(at, _)| at).is_ok() {
                continue;
            }
            let name = pool.hosts[*id as usize];
            if !name.starts_with("obj_to_") {
                continue;
            }
            // Keep explicitly named SDK imports, even if an ordinary
            // numeric conversion uses the same accessor elsewhere.
            let Helper::Word(ty, part) = helper else {
                return false;
            };
            if accessors(ty).unwrap().1.get(*part) != Some(&name) {
                return false;
            }
            reads.insert(name);
            if matches!(ty, Ty::U256 | Ty::I256) {
                wide.insert(name);
            }
        }
    }
    // Two generic imports should displace a complete wide operand and
    // two other reads. For a narrower module require an existing symbol
    // constructor to replace as well. Pure arithmetic keeps its dedicated
    // writers and can use the lighter read-only plan in memory mode.
    (wide.len() >= 4 && reads.len() >= 6)
        || (reads.len() >= 3
            && pool.hosts.contains(&"symbol_new_from_linear_memory")
            && Writes::plan(pool, layout, adapters).is_some())
}

#[cfg(test)]
#[path = "../../../../tests/internal/wide_reads.rs"]
mod tests;
