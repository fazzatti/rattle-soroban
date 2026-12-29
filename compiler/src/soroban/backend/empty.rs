//! Share existing bulk constructors for empty SDK values and equivalent
//! typed maps. Each invocation still produces one fresh object. Explicit
//! host operations retain their named imports, including ABI catalogues.
mod endpoints;
mod signed_difference;
mod vector_edits;

use super::*;

// Sparse and dense map construction agree for sorted, unique SDK field
// names exactly when no payload word is Void. Use only definite wire types.
pub(super) fn required(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Bool
            | Ty::U32
            | Ty::I32
            | Ty::U64
            | Ty::I64
            | Ty::U128
            | Ty::I128
            | Ty::U256
            | Ty::I256
            | Ty::Timepoint
            | Ty::Duration
            | Ty::Address
            | Ty::MuxedAddress
            | Ty::Bytes
            | Ty::BytesN(_)
            | Ty::String
            | Ty::Symbol
            | Ty::Map(..)
            | Ty::Vec(_)
    )
}

// A wire Option's is_some compares its word with Void. Admit only a publish
// that starts the true arm with direct local reads, including that exact
// word. No assignments, nested branches, or second uses inherit the fact.
// An adapter is shared by every site with the same logical call.
fn event_presence<'a>(
    code: &'a [Step],
    present: Option<u32>,
    events: &mut BTreeMap<&'a Call, bool>,
) {
    for (i, step) in code.iter().enumerate() {
        match step {
            Step::Call(
                c @ Call {
                    op: Op::Event(_), ..
                },
            ) => {
                let safe = c.args.iter().all(required)
                    || (i == c.args.len()
                        && c.args.iter().zip(&code[..i]).all(|(t, arg)| {
                            matches!(arg, Step::Get(id) if required(t)
                            || (Some(*id) == present && matches!(t, Ty::Option(_))))
                        }));
                *events.entry(c).or_insert(true) &= safe;
            }
            Step::If(yes, no) => {
                let slot = match &code[..i] {
                    [.., Step::Get(id), Step::Call(Call {
                        op: Op::IsSome,
                        args,
                        ret: Ty::Bool,
                    })] if matches!(args.as_slice(), [Ty::Option(_)]) => Some(*id),
                    _ => None,
                };
                event_presence(yes, slot, events);
                event_presence(no, None, events);
            }
            Step::While(a, b) | Step::Bounded(a, b, _) => {
                event_presence(a, None, events);
                event_presence(b, None, events);
            }
            Step::Block(body) => event_presence(body, None, events),
            _ => {}
        }
    }
}

impl Pool {
    pub(super) fn merge_record_constructors(
        &mut self,
        program: &Program,
        layout: &Layout,
        adapters: &mut [Adapter],
    ) {
        let index = |name: &str| self.hosts.iter().position(|id| *id == name);
        let (Some(dense), Some(sparse)) = (
            index("map_new_from_linear_memory"),
            index("sparse_map_new_from_linear_memory"),
        ) else {
            return;
        };
        // A raw call may observe or overwrite compiler-owned buffers. It
        // must also retain the exact host import requested by the source.
        if layout.helpers.iter().any(|helper| {
            matches!(helper,
            Helper::Typed(Call { op: Op::Host(id), .. }) if id.contains("linear_memory"))
        }) {
            return;
        }
        let mut events = BTreeMap::new();
        for method in &program.methods {
            event_presence(&method.code, None, &mut events);
        }
        // Unclassified uses (e.g. rebuilding an arbitrary decoded record)
        // pin their original import. Ignore provisional internal call IDs.
        let removable = |src: usize| {
            layout
                .helpers
                .iter()
                .zip(adapters.iter())
                .all(|(helper, body)| {
                    let safe = match helper {
                        Helper::Typed(Call {
                            op: Op::Pack(_),
                            args,
                            ..
                        }) => args.iter().all(required),
                        Helper::Typed(c) => events.get(c) == Some(&true),
                        _ => false,
                    };
                    safe || !body.ops.iter().enumerate().any(|(pc, op)| {
                        matches!(op, I::Call(id) if *id as usize == src)
                            && body
                                .checks
                                .binary_search_by_key(&pc, |&(at, _)| at)
                                .is_err()
                    })
                })
        };
        // Prefer dense, which avoids sparse's extra sortedness check. Never
        // change an individual call unless the whole import disappears.
        let Some((from, to)) = [(sparse, dense), (dense, sparse)]
            .into_iter()
            .find(|&(from, _)| removable(from))
        else {
            return;
        };
        let mut redirects = vec![None; self.hosts.len()];
        redirects[from] = Some(to);
        self.redirect(adapters, &redirects, false);
    }

    pub(super) fn merge_empty(&mut self, layout: &Layout, adapters: &mut [Adapter]) {
        let mut redirects = vec![None; self.hosts.len()];
        for (single, bulk) in [
            ("vec_new", "vec_new_from_linear_memory"),
            ("bytes_new", "bytes_new_from_linear_memory"),
            ("map_new", "map_new_from_linear_memory"),
        ] {
            let Some(src) = self.hosts.iter().position(|name| *name == single) else {
                continue;
            };
            if layout.helpers.iter().any(|h| {
                matches!(
                    h, Helper::Typed(Call {op: Op::ExplicitHost(id), ..}) if id == single
                )
            }) {
                continue;
            }
            redirects[src] = self.hosts.iter().position(|name| *name == bulk);
            // At count zero neither table has entries. Sparse omission
            // and key ordering cannot affect this one fresh, empty map.
            if single == "map_new" && redirects[src].is_none() {
                redirects[src] = self
                    .hosts
                    .iter()
                    .position(|name| *name == "sparse_map_new_from_linear_memory");
            }
        }
        if redirects.iter().all(Option::is_none) {
            return;
        }
        self.redirect(adapters, &redirects, true);
    }

    pub(super) fn redirect(
        &mut self,
        adapters: &mut [Adapter],
        redirects: &[Option<usize>],
        empty: bool,
    ) {
        // Assign final import numbers before resolving any forward edges.
        let mut positions = vec![0; self.hosts.len()];
        let mut kept = Vec::new();
        for (i, name) in self.hosts.iter().enumerate() {
            if redirects[i].is_none() {
                positions[i] = kept.len() as u32;
                kept.push(*name);
            }
        }
        self.hosts = kept;
        for body in adapters {
            let mut calls = body.checks.iter_mut().peekable();
            let mut offsets = body.dynamic.iter_mut().peekable();
            let ops = std::mem::take(&mut body.ops);
            body.ops.reserve(ops.len());
            for (i, mut op) in ops.into_iter().enumerate() {
                // Internal and host calls share provisional indices. Only
                // the former have relocations. Keep the dynamic scratch
                // address pointed at its own instruction after insertion.
                if let Some((pc, _)) = calls.next_if(|(pc, _)| *pc == i) {
                    *pc = body.ops.len();
                } else if let Some(pc) = offsets.next_if(|pc| **pc == i) {
                    *pc = body.ops.len();
                } else if let I::Call(id) = &mut op {
                    let old = *id as usize;
                    if let Some(to) = redirects[old] {
                        // A map takes two offsets and a length, a vector
                        // or bytes one offset and a length. At zero no
                        // key, value or data byte is read.
                        if empty {
                            let zero = I::I64Const(adapters::u32val(0));
                            let target = self.hosts[positions[to] as usize];
                            let argc = host::get(target).unwrap().3.len();
                            body.ops.extend(std::iter::repeat_n(zero, argc));
                        }
                        *id = positions[to];
                    } else {
                        *id = positions[old];
                    }
                }
                body.ops.push(op);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/empty_maps.rs"]
mod map_tests;
