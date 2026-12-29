//! Share one insertion import for infrequent SDK vector edits. Deletion
//! uses the same strict index check as replacement. The intermediate
//! vector costs a copy, so exclude repeated edits and handle observers.
use super::*;
use adapters::u32val;
use I::{I64Const as K, LocalGet as G};

enum Edit {
    Replace,
    Append,
    Fixed { first: usize, count: usize },
}

// The zero-page arm starts with a new empty vector. Its successive
// indices are known even when a cache surrounds the entire constructor.
// Neither the bulk arm nor the cache is part of the edit.
fn fixed(hosts: &[&str], ops: &[I<'_>], first: usize, n: usize, push: u32) -> bool {
    if !(1..=6).contains(&n) {
        return false;
    }
    let empty = match &ops[..first] {
        [.., I::Else, K(4), K(4), I::Call(id)] => {
            hosts.get(*id as usize) == Some(&"vec_new_from_linear_memory")
        }
        [.., I::Else, I::Call(id)] => hosts.get(*id as usize) == Some(&"vec_new"),
        _ => false,
    };
    empty
        && matches!(ops.get(first + 2 * n), Some(I::End))
        && (0..n).all(|i| {
            matches!(&ops[first + 2 * i..][..2],
                [G(arg), I::Call(id)] if *arg == i as u32 && *id == push)
        })
}

// Count all callers of the dynamic edits, including private functions.
// Reject loops, recursion and repeated calls along either arm of a branch.
fn cold(program: &Program, roots: &[page::Dependencies<'_>], edits: &[usize]) -> bool {
    let callers = page::Dependencies::callers(roots, edits);
    let graph = roots
        .iter()
        .filter(|r| callers.contains(r.name))
        .map(|r| (r.name, r))
        .collect::<BTreeMap<_, _>>();
    let mut affected = 0;
    let mut public = 0;
    for root in roots {
        if !program.defs.functions[root.name].public {
            continue;
        }
        public += 1;
        if graph.contains_key(root.name) {
            affected += 1;
            let mut work = vec![root];
            let mut seen = BTreeSet::new();
            while let Some(r) = work.pop() {
                if r.repeats || !seen.insert(r.name) {
                    return false;
                }
                work.extend(r.methods.iter().filter_map(|name| graph.get(name).copied()));
            }
        }
    }
    affected > 0 && affected * 4 <= public
}

impl Pool {
    pub(in crate::soroban::backend) fn merge_vector_edits(
        &mut self,
        program: &Program,
        layout: &Layout,
        bodies: &mut [Adapter],
        spaces: &[linear::Space],
        roots: &[page::Dependencies<'_>],
    ) {
        let find = |name| self.hosts.iter().position(|&s| s == name).map(|i| i as u32);
        let (Some(put), Some(push), Some(del), Some(len), None) = (
            find("vec_put"),
            find("vec_push_back"),
            find("vec_del"),
            find("vec_len"),
            find("vec_insert"),
        ) else {
            return;
        };
        if bodies.len() != layout.helpers.len()
            || layout.uses.len() != bodies.len()
            || spaces.len() != program.methods.len()
            || roots.len() != spaces.len()
            || spaces.iter().any(|s| s.observes_handles)
            || !program.defs.no_user_conversions()
        {
            return;
        }
        let mut changes = Vec::new();
        let mut dynamic = Vec::new();
        for (id, (helper, body)) in layout.helpers.iter().zip(bodies.iter()).enumerate() {
            let mut sites = body.ops.iter().enumerate().filter_map(|(pc, op)| {
                (matches!(op, I::Call(n) if *n == put || *n == push)
                    && body
                        .checks
                        .binary_search_by_key(&pc, |&(at, _)| at)
                        .is_err())
                .then_some(pc)
            });
            let Some(pc) = sites.next() else { continue };
            if !body.checks.is_empty() || !body.dynamic.is_empty() {
                return;
            }
            let count = 1 + sites.count();
            let change = match helper {
                Helper::Vector(n)
                    if pc > 0 && count == *n && fixed(&self.hosts, &body.ops, pc - 1, *n, push) =>
                {
                    Edit::Fixed {
                        first: pc - 1,
                        count: *n,
                    }
                }
                Helper::Typed(Call {
                    op: Op::Host(name),
                    args,
                    ret: Ty::Vec(t),
                }) if matches!(**t, Ty::Bool | Ty::U32 | Ty::I32 | Ty::Address | Ty::Symbol)
                    && body.locals == 0
                    && layout.direct.contains(&id) =>
                {
                    dynamic.push(id);
                    match (name.as_str(), &args[..], &body.ops[..]) {
                        ("vec_put", [Ty::Vec(v), Ty::U32, x], [G(0), G(1), G(2), I::Call(n)])
                            if *n == put && v == t && x == &**t =>
                        {
                            Edit::Replace
                        }
                        ("vec_push_back", [Ty::Vec(v), x], [G(0), G(1), I::Call(n)])
                            if *n == push && v == t && x == &**t =>
                        {
                            Edit::Append
                        }
                        _ => return,
                    }
                }
                _ => return,
            };
            changes.push((id, change));
        }
        // A nested adapter could introduce a use outside the method graph.
        // Validate both imports and all relocations before changing either.
        if !changes.iter().any(|(_, e)| matches!(e, Edit::Replace))
            || !changes.iter().any(|(_, e)| !matches!(e, Edit::Replace))
            || dynamic.iter().map(|&id| layout.uses[id]).sum::<usize>() > 4
            || bodies.iter().any(|b| {
                b.checks
                    .iter()
                    .any(|&(_, i)| dynamic.contains(&(i as usize)))
            })
            || !cold(program, roots, &dynamic)
        {
            return;
        }
        for (id, change) in changes {
            let ops = &mut bodies[id].ops;
            match change {
                Edit::Replace => {
                    ops.splice(2..2, [I::Call(del), G(1)]);
                }
                Edit::Append => {
                    ops.splice(1..1, [G(0), I::Call(len)]);
                }
                Edit::Fixed { first, count } => {
                    for i in (0..count).rev() {
                        ops.insert(first + 2 * i, K(u32val(i)));
                    }
                }
            }
        }
        self.hosts[put as usize] = "vec_insert";
        let mut redirects = vec![None; self.hosts.len()];
        redirects[push as usize] = Some(put as usize);
        self.redirect(bodies, &redirects, false);
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/vector_edits.rs"]
mod tests;
