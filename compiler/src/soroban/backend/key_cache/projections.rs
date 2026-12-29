//! Forward fields of immutable SDK maps that are also needed as whole
//! objects. E.g. a transfer reads two snapshots, then passes both to a
//! policy contract. Keep their real host maps and their last two sets of
//! input words. A different handle (even for an equal map) takes map_get
//! unless the closed producer proof excludes all misses.
use super::*;

struct Rows {
    base: usize,
    fields: usize,
}

impl Rows {
    // Each row is [field words in canonical name order, returned handle].
    fn slot(&self, index: usize) -> w::MemArg {
        w::MemArg {
            offset: (self.base + 8 * index) as u64,
            align: 3,
            memory_index: 0,
        }
    }

    fn save(&self, body: &mut Adapter) {
        let n = self.fields;
        let mut pack = std::mem::take(&mut body.ops);
        let bytes = (n + 1) * 8;
        body.ops.extend([
            P((self.base + bytes) as i32),
            P(self.base as i32),
            P(bytes as i32),
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
        ]);
        // Use the first row directly as the host input buffer. Keep the
        // field permutation and the original immutable key descriptors.
        for i in 0..n {
            pack[3 * i] = P((self.base + 8 * i) as i32);
        }
        pack[3 * n + 1] = K(u32val(self.base));
        body.ops.push(P(0));
        body.ops.extend(pack);
        body.ops
            .extend([I::I64Store(self.slot(n)), P(0), I::I64Load(self.slot(n))]);
    }

    fn read(&self, body: &mut Adapter, field: usize, sealed: bool) {
        let original = std::mem::take(&mut body.ops);
        for i in [0, self.fields + 1] {
            body.ops.extend([
                G(0),
                P(0),
                I::I64Load(self.slot(i + self.fields)),
                I::I64Eq,
                // Cold rows contain zero, which is not a host map.
                G(0),
                I::I64Eqz,
                I::I32Eqz,
                I::I32And,
                I::If(Block::Result(I64)),
                P(0),
                I::I64Load(self.slot(i + field)),
                I::Else,
            ]);
        }
        if sealed {
            // Do not silently return the wrong row on an invariant failure.
            body.ops.push(I::Unreachable);
        } else {
            body.ops.extend_from_slice(&original[..3]);
        }
        body.ops.extend([I::End, I::End]);
        // The SDK field decoder must still run on each hit and miss.
        body.ops.extend(original.into_iter().skip(3));
    }
}

fn bulk(body: &Adapter, hosts: &[&str], order: &[u32], base: usize) -> bool {
    let [writes @ .., K(table), K(ptr), K(len), I::Call(id)] = body.ops.as_slice() else {
        return false;
    };
    let n = order.len();
    let keys = (*table as u64 >> 32) as usize;
    let src = (*ptr as u64 >> 32) as usize;
    writes.len() == n * 3
        && *len == u32val(n)
        && *table == u32val(keys)
        && *ptr == u32val(src)
        && base.saturating_sub(keys) >= n * 8
        && base.saturating_sub(src) >= n * 8
        && keys.abs_diff(src) >= n * 8
        && matches!(
            hosts.get(*id as usize).copied(),
            Some("map_new_from_linear_memory" | "sparse_map_new_from_linear_memory")
        )
        && order.iter().enumerate().all(|(i, &arg)| {
            matches!(&writes[i * 3..][..3], [P(at), G(local), I::I64Store(mem)]
                if *at as u32 as usize == src + i * 8 && *local == arg
                    && (mem.memory_index, mem.align, mem.offset) == (0, 3, 0))
        })
}

#[derive(Default)]
struct Uses {
    width: usize,
    packs: Vec<usize>,
    fields: Vec<(usize, usize)>,
}

pub(super) fn reserve(
    program: &Program,
    layout: &Layout,
    pool: &mut Pool,
    adapters: &mut [Adapter],
    start: usize,
    total: usize,
) -> usize {
    let defs = &program.defs;
    let Some(get) = pool.hosts.iter().position(|h| *h == "map_get") else {
        return 0;
    };
    let mut plans = BTreeMap::<_, Uses>::new();
    for (id, (helper, body)) in layout.helpers.iter().zip(adapters.iter()).enumerate() {
        let Helper::Typed(c) = helper else { continue };
        if !body.checks.is_empty() || !body.dynamic.is_empty() {
            continue;
        }
        match (&c.op, &c.ret, c.args.as_slice()) {
            (Op::Pack(names), Ty::Named(name), args) => {
                let Some(Data::Struct(fields)) = defs.types.get(name) else {
                    continue;
                };
                if (2..=4).contains(&fields.len())
                    && names.len() == fields.len()
                    && args.len() == fields.len()
                    // Do not wrap a constructor reserved for immutable
                    // two-word ledger keys or shared event maps.
                    && !layout.event_maps.contains(&id)
                    && !defs.storage.values().any(|slot| slot.keys.contains(&c.ret))
                    && names
                        .iter()
                        .enumerate()
                        .all(|(i, key)| !names[..i].contains(key))
                    && names.iter().zip(args).all(|(k, t)| {
                        empty::required(t) && fields.iter().any(|(key, ty)| k == key && t == ty)
                    })
                    && bulk(body, &pool.hosts, &records::field_order(names), start)
                {
                    let plan = plans.entry(name).or_default();
                    plan.width = fields.len();
                    plan.packs.push(id);
                }
            }
            (Op::Field(key), ty, [Ty::Named(name)]) => {
                let Some(Data::Struct(fields)) = defs.types.get(name) else {
                    continue;
                };
                let Ok(symbol) = soroban_env_common::Symbol::try_from_small_bytes(key.as_bytes())
                else {
                    continue;
                };
                if fields.iter().any(|(k, t)| k == key && t == ty)
                    && matches!(body.ops.as_slice(), [G(0), K(word), I::Call(host), ..]
                        if *word == symbol.to_val().get_payload() as i64 && *host as usize == get)
                {
                    let index = fields.iter().filter(|(k, _)| k < key).count();
                    plans.entry(name).or_default().fields.push((id, index));
                }
            }
            _ => {}
        }
    }
    let mut extra = 0;
    let mut remove = false;
    for uses in plans.into_values() {
        // Do not burden occasional projections or a read-only decoder.
        if uses.packs.is_empty()
            || uses.fields.len() < 2
            || uses
                .fields
                .iter()
                .map(|&(i, _)| layout.uses[i])
                .sum::<usize>()
                < 4
        {
            continue;
        }
        let bytes = 2 * (uses.width + 1) * 8;
        if total.saturating_add(extra + bytes) > 65536 {
            continue;
        }
        let rows = Rows {
            base: start + extra,
            fields: uses.width,
        };
        let sealed = matches!(uses.packs.as_slice(), [id]
            if closed::exclusive(program, layout, adapters, *id, &uses.fields, get as u32));
        remove |= sealed;
        for id in uses.packs {
            rows.save(&mut adapters[id]);
        }
        for (id, field) in uses.fields {
            rows.read(&mut adapters[id], field, sealed);
        }
        extra += bytes;
    }
    if remove {
        closed::remove(pool, adapters, get as u32);
    }
    extra
}

#[cfg(test)]
#[path = "../../../../tests/internal/map_projections.rs"]
mod tests;
