//! A separate, read-only plan for primitive arithmetic. Four or more
//! distinct object accessors can share two host imports, including the
//! pair already used by independent SDK serialization methods.
//! Keep native constructors and the fast immediate arms unchanged.
use super::*;
use crate::soroban::backend::integers::accessors;

fn numeric(t: &Ty) -> bool {
    match t {
        Ty::Void | Ty::Bool => true,
        Ty::Option(item) => numeric(item),
        Ty::Tuple(items) => items.iter().all(numeric),
        _ => matches!(
            t,
            Ty::U8
                | Ty::I8
                | Ty::U16
                | Ty::I16
                | Ty::U32
                | Ty::I32
                | Ty::U64
                | Ty::I64
                | Ty::U128
                | Ty::I128
        ),
    }
}

// Exclude user loops, calls into other methods, explicit host operations
// and untyped values. The extra object created on a cache miss must not
// affect a contract's observations of subsequent relative handles.
fn arithmetic(code: &[Step]) -> bool {
    code.iter().all(|step| match step {
        Step::Block(block) => arithmetic(block),
        Step::If(a, b) => arithmetic(a) && arithmetic(b),
        Step::Call(c) => {
            !matches!(c.op, Op::Host(_) | Op::ExplicitHost(_))
                && numeric(&c.ret)
                && c.args.iter().all(numeric)
        }
        Step::Get(_) | Step::Set(_) | Step::Leave(_) | Step::Drop | Step::Return => true,
        _ => false,
    })
}

fn closed(method: &Method) -> bool {
    method.locals.iter().all(numeric) && arithmetic(&method.code)
}

// These imports can coexist with the reader in separate methods. Buffer
// addresses must be compiler-assigned. An explicit address in any export
// could observe the relocated data or overwrite the cache.
fn codec_host(name: &str) -> bool {
    matches!(
        name,
        "serialize_to_bytes"
            | "deserialize_from_bytes"
            | "bytes_copy_to_linear_memory"
            | "bytes_new_from_linear_memory"
            | "string_new_from_linear_memory"
            | "bytes_to_string"
            | "bytes_get"
            | "bytes_len"
            | "bytes_slice"
            | "vec_get"
    )
}

pub(in crate::soroban::backend) fn eligible(
    program: &Program,
    pool: &Pool,
    layout: &Layout,
    adapters: &[Adapter],
    spaces: &[linear::Space],
    total: usize,
    roots: &[page::Dependencies<'_>],
) -> bool {
    // Only consider modules already using a bounded page for SDK tuples.
    // The second pass reserves the cache *before* all tuple scratch.
    if total > 1024 - READ_BUFFER
        || !pool.hosts.contains(&"vec_new_from_linear_memory")
        || spaces.iter().any(|s| !s.inputs.is_empty())
        || layout.helpers.len() != adapters.len()
    {
        return false;
    }
    let reuse = pool.hosts.contains(&"serialize_to_bytes")
        && pool.hosts.contains(&"bytes_copy_to_linear_memory");
    if !reuse && (spaces.iter().any(|s| s.observes_handles) || !program.methods.iter().all(closed))
    {
        return false;
    }
    let mut reads = BTreeSet::new();
    for (helper, body) in layout.helpers.iter().zip(adapters) {
        if matches!(
            helper,
            Helper::ArrayInput
                | Helper::Window(_)
                | Helper::Buffer(_)
                | Helper::Endian(_)
                | Helper::ScratchRead
        ) || !body.dynamic.is_empty()
            || matches!(
                helper, Helper::Typed(Call { op: Op::Host(id) | Op::ExplicitHost(id), .. }) if id.contains("linear_memory")
            )
        {
            return false;
        }
        for (pc, op) in body.ops.iter().enumerate() {
            let I::Call(id) = op else { continue };
            if body.checks.binary_search_by_key(&pc, |&(at, _)| at).is_ok() {
                continue;
            }
            let name = pool.hosts[*id as usize];
            match name {
                "vec_new_from_linear_memory"
                | "obj_from_i64"
                | "obj_from_u64"
                | "obj_from_i128_pieces"
                | "obj_from_u128_pieces" => {}
                _ if reuse && codec_host(name) => {}
                _ => {
                    let Helper::Word(t @ (Ty::I64 | Ty::U64 | Ty::I128 | Ty::U128), part) = helper
                    else {
                        return false;
                    };
                    if accessors(t).unwrap().1.get(*part) != Some(&name) {
                        return false;
                    }
                    reads.insert(name);
                }
            }
        }
    }
    if reads.len() < 4 || !reuse {
        return reads.len() >= 4;
    }
    if roots.len() != program.methods.len() || spaces.len() != roots.len() {
        return false;
    }
    // Follow the actual adapter edges (including private helper calls)
    // back to every method that can read a limb. A disconnected payload
    // observer still sees the same allocations. Each connected component
    // is protected by Space::plans, including observers above a callee.
    let words = layout
        .helpers
        .iter()
        .map(|h| matches!(h, Helper::Word(Ty::I64 | Ty::U64 | Ty::I128 | Ty::U128, _)))
        .collect();
    let affected = page::reach(adapters, roots, words);
    !affected.is_empty()
        && program.methods.iter().zip(spaces).all(|(m, space)| {
            !affected.contains(m.name.as_str()) || (!space.observes_handles && closed(m))
        })
}

impl Body<'_> {
    // Arguments are the checked object, a tagged u32 payload length and
    // a private byte offset. Narrow objects always request offset zero,
    // so they cannot read a stale upper word after evicting a wide one.
    pub(in crate::soroban::backend) fn numeric_read(&mut self) {
        self.ops(&[G(0)]);
        // A writer may share the page, never the two immutable cache slots.
        let base = if self.imports.writes == Writes::default() {
            0
        } else {
            FIRST
        };
        self.cached_payload(base, G(1));
        self.ops(&[G(2), I::I32WrapI64, I::I32Add, I::I64Load(at(8)), S(0)]);
        self.big_endian(0);
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/numeric_reads.rs"]
mod tests;
