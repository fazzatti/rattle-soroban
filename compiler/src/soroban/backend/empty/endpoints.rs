//! A checked first/last request already knows the collection length.
//! A direct SDK endpoint can use the same indexed getter. A raw host
//! request pins its import, even if it has the identical wire signature.
//! Share an indexed getter, deletion or insertion only when the endpoint
//! import can disappear. Keep the logical call and decoded value unchanged.
use super::*;
use adapters::u32val;
use I::{I64Const as K, LocalGet as G};

// Both a typed unchecked read and a fallible SDK read issue a single
// host call on the saved receiver. The latter returns the raw Val so the
// caller can decide how to decode it. Its optional bounds test lives in
// the caller too. Neither decision depends on which endpoint is imported.
fn eligible(helper: &Helper, body: &Adapter, pc: usize, name: &str, len: Option<u32>) -> bool {
    // No provisional local call or scratch constant may masquerade as
    // part of the host-access prefix. All later relocations shift equally.
    if body.checks.first().is_some_and(|&(at, _)| at <= pc)
        || body.dynamic.first().is_some_and(|&at| at <= pc)
    {
        return false;
    }
    match helper {
        // Mutation lowering has already evaluated the receiver and saved
        // the removed value. A checked pop skips the edit on an empty
        // collection. The unchecked read retains its IndexBounds error.
        Helper::Typed(Call {
            op: Op::Host(id),
            args,
            ret,
        }) if id == name && matches!(name, "vec_pop_front" | "vec_pop_back" | "bytes_pop") => {
            matches!(&body.ops[..pc], [G(0)])
                && args.as_slice() == std::slice::from_ref(ret)
                && matches!(
                    (name, ret),
                    ("vec_pop_front" | "vec_pop_back", Ty::Vec(_)) | ("bytes_pop", Ty::Bytes)
                )
        }
        Helper::Typed(Call {
            op: Op::Host(id),
            args,
            ret: Ty::Vec(t),
        }) if id == name && name == "vec_push_front" => {
            matches!(&body.ops[..pc], [G(0), G(1)])
                && matches!(args.as_slice(), [Ty::Vec(v), item] if v == t && **t == *item)
        }
        Helper::Typed(Call {
            op: Op::Optional(Optional::Lookup(id, inner)),
            args,
            ..
        }) if id == name
            && match args.as_slice() {
                [Ty::Vec(t)] => name.starts_with("vec_") && **t == *inner,
                [Ty::Bytes | Ty::BytesN(_)] => {
                    name.starts_with("bytes_") && matches!(inner, Ty::U8 | Ty::U32)
                }
                _ => false,
            } =>
        {
            matches!(&body.ops[..pc],
                [G(0), I::Call(size), K(4), I::I64Ne, I::If(Block::Result(I64)), G(0)]
                if Some(*size) == len)
        }
        Helper::Typed(Call {
            op: Op::Host(id),
            args,
            ret,
        }) if id == name && matches!(&body.ops[..pc], [G(0)]) => match args.as_slice() {
            [Ty::Bytes | Ty::BytesN(_)] => name.starts_with("bytes_") && *ret == Ty::U32,
            [Ty::Vec(t)] => name.starts_with("vec_") && (*ret == Ty::Val || **t == *ret),
            _ => false,
        },
        _ => false,
    }
}

fn index(body: &mut Adapter, pc: usize, last: Option<u32>) {
    let extra = if let Some(len) = last.filter(|_| pc == 1) {
        // An unchecked SDK last() must also fail on an empty input. In
        // that case the index wraps to u32::MAX, still a canonical U32Val.
        // The indexed getter raises the same Object/IndexBounds error.
        // A separate try_last guard has already discarded its length.
        // Read the same immutable object, never re-evaluate the receiver.
        body.ops
            .splice(pc..pc, [G(0), I::Call(len), K(1 << 32), I::I64Sub]);
        4
    } else if last.is_some() {
        // Preserve the tagged length returned by the one host read. The
        // subtraction executes only on the nonempty arm. It decrements
        // the u32 payload, leaving the low 32 bits (tag 4) untouched.
        let slot = 1 + body.locals;
        body.locals += 1;
        body.ops.insert(2, I::LocalTee(slot));
        body.ops
            .splice(pc + 1..pc + 1, [G(slot), K(1 << 32), I::I64Sub]);
        4
    } else {
        body.ops.insert(pc, K(u32val(0)));
        1
    };
    for (at, _) in &mut body.checks {
        *at += extra;
    }
    for at in &mut body.dynamic {
        *at += extra;
    }
}

impl Pool {
    pub(in super::super) fn merge_endpoints(&mut self, layout: &Layout, bodies: &mut [Adapter]) {
        let mut redirects = vec![None; self.hosts.len()];
        let position = |name: &str| self.hosts.iter().position(|h| *h == name);
        'endpoint: for (name, size, get, last) in [
            ("vec_front", "vec_len", "vec_get", false),
            ("vec_back", "vec_len", "vec_get", true),
            ("bytes_front", "bytes_len", "bytes_get", false),
            ("bytes_back", "bytes_len", "bytes_get", true),
            ("vec_pop_front", "vec_len", "vec_del", false),
            ("vec_pop_back", "vec_len", "vec_del", true),
            ("bytes_pop", "bytes_len", "bytes_del", true),
            ("vec_push_front", "vec_len", "vec_insert", false),
        ] {
            let (Some(src), Some(dst)) = (position(name), position(get)) else {
                continue;
            };
            // The front index is constant even if a module has only
            // unchecked reads and consequently no length import.
            let len = position(size).map(|id| id as u32);
            if last && len.is_none() {
                continue;
            }
            let mut sites = vec![];
            for (id, body) in bodies.iter().enumerate() {
                for (pc, op) in body.ops.iter().enumerate() {
                    if matches!(op, I::Call(n) if *n as usize == src)
                        && body
                            .checks
                            .binary_search_by_key(&pc, |&(at, _)| at)
                            .is_err()
                    {
                        if !eligible(&layout.helpers[id], body, pc, name, len) {
                            continue 'endpoint;
                        }
                        // For insert, the index precedes the saved item.
                        sites.push((id, if name == "vec_push_front" { 1 } else { pc }));
                    }
                }
            }
            for (id, pc) in sites {
                index(&mut bodies[id], pc, len.filter(|_| last));
            }
            redirects[src] = Some(dst);
        }
        if redirects.iter().any(Option::is_some) {
            self.redirect(bodies, &redirects, false);
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/endpoints.rs"]
mod tests;
