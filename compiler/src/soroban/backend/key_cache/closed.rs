//! A map lookup can disappear only if every projected handle still has
//! a private row. A single private leaf constructs the type. Its direct
//! callers create at most two rows and never receive one. Those callers,
//! the leaf and all functions receiving a row may call ordinary helpers,
//! but none of those helpers can indirectly construct another row.
//!
//! A batch loop may call such a caller repeatedly. No row is live across
//! iterations: only the leaf returns one, and no other operation produces
//! one (including casts, reads, conversions and nested field selections).
use super::*;

#[derive(Default)]
struct Uses<'a> {
    calls: Vec<&'a str>,
    packs: usize,
    input: bool,
    repeats: bool,
}

impl<'a> Uses<'a> {
    fn scan(&mut self, code: &'a Code, pack: &Call) -> bool {
        code.iter().all(|step| match step {
            Step::Call(c) if c.ret == pack.ret => {
                self.packs += 1;
                c == pack
            }
            Step::Call(Call {
                op: Op::Host(name) | Op::ExplicitHost(name),
                ..
            }) => name != "map_get",
            Step::Invoke(name) => {
                self.calls.push(name);
                true
            }
            Step::Block(body) => self.scan(body, pack),
            Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
                self.repeats |= !matches!(step, Step::If(..));
                self.scan(a, pack) && self.scan(b, pack)
            }
            Step::Old(_) | Step::Result | Step::Response(_) => false,
            _ => true,
        })
    }
}

fn closed(program: &Program, pack: &Call) -> bool {
    let mut producer = None;
    let mut graph = BTreeMap::new();
    for method in &program.methods {
        let sig = &program.defs.functions[&method.name];
        let mut uses = Uses {
            input: sig.args.iter().any(|(_, t)| t == &pack.ret),
            ..Uses::default()
        };
        if (uses.input && sig.public) || !uses.scan(&method.code, pack) {
            return false;
        }
        if sig.ret == pack.ret {
            if producer.is_some()
                || sig.public
                || uses.input
                || uses.repeats
                || uses.packs != 1
                || !matches!(method.code.last(), Some(Step::Call(c)) if c == pack)
            {
                return false;
            }
            producer = Some(method.name.as_str());
        } else if uses.packs != 0 {
            return false;
        }
        graph.insert(method.name.as_str(), uses);
    }
    let Some(leaf) = producer else { return false };
    let mut work = Vec::new();
    for (&name, uses) in &graph {
        if uses.calls.iter().any(|target| !graph.contains_key(target)) {
            return false;
        }
        let count = uses.calls.iter().filter(|&&call| call == leaf).count();
        if count > 2 || (count != 0 && (name == leaf || uses.input || uses.repeats)) {
            return false;
        }
        if count != 0 || name == leaf || uses.input {
            work.extend(uses.calls.iter().copied().filter(|&call| call != leaf));
        }
    }
    let mut seen = BTreeSet::new();
    while let Some(name) = work.pop() {
        if !seen.insert(name) {
            continue;
        }
        let uses = &graph[name];
        if uses.calls.contains(&leaf) {
            return false;
        }
        work.extend_from_slice(&uses.calls);
    }
    true
}

// A constructor called from another adapter could evict a live row.
// A second map_get consumer (including an explicit import) pins the
// original ABI. Internal calls with the same numeric ID are relocations.
pub(super) fn exclusive(
    program: &Program,
    layout: &Layout,
    bodies: &[Adapter],
    pack: usize,
    fields: &[(usize, usize)],
    get: u32,
) -> bool {
    let Helper::Typed(c) = &layout.helpers[pack] else {
        return false;
    };
    layout.uses[pack] == 1
        && bodies.iter().enumerate().all(|(id, body)| {
            !body
                .checks
                .iter()
                .any(|&(_, helper)| helper as usize == pack)
                && body.ops.iter().enumerate().all(|(pc, op)| {
                    !matches!(op, I::Call(n) if *n == get)
                        || (pc == 2 && fields.iter().any(|&(i, _)| i == id))
                        || body.checks.binary_search_by_key(&pc, |&(at, _)| at).is_ok()
                })
        })
        && closed(program, c)
}

// This is called before the original two-word key template is saved.
// Removing an import never changes an instruction offset or helper ID.
pub(super) fn remove(pool: &mut Pool, bodies: &mut [Adapter], get: u32) {
    pool.hosts.remove(get as usize);
    for body in bodies {
        for (pc, op) in body.ops.iter_mut().enumerate() {
            if let I::Call(id) = op {
                if body
                    .checks
                    .binary_search_by_key(&pc, |&(at, _)| at)
                    .is_err()
                {
                    debug_assert_ne!(*id, get);
                    *id -= u32::from(*id > get);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/closed_projections.rs"]
mod tests;
