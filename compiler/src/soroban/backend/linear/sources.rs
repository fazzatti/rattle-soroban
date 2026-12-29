//! A checked read from a private row can use its original scalar local
//! while both bindings are unchanged. Even when an array is reassigned
//! after a selection, the initial comparisons need no indirect loads.
//! Keep the actual allocation, any computations and every dynamic access.
use super::*;
use Step::{Get, Set};

type Rows = BTreeMap<u32, (Ty, Vec<Option<u32>>)>;

fn packed(code: &[Step], types: &[Ty], slot: u32) -> Option<(Ty, Vec<Option<u32>>)> {
    let [args @ .., Step::Call(pack), Step::Call(view)] = code else {
        return None;
    };
    let ty = types.get(slot as usize)?;
    let Ty::Array(t, n) = ty else { return None };
    if !(1..=32).contains(n)
        || !matches!(
            **t,
            Ty::U32 | Ty::I32 | Ty::I16 | Ty::U16 | Ty::I8 | Ty::Bool
        )
        || !matches!(&pack.op,Op::Pack(fields) if fields.is_empty())
        || !matches!(&pack.ret,Ty::Vec(elem) if elem==t)
        || pack.args.len() != *n as usize
        || !pack.args.iter().all(|v| v == t.as_ref())
        || view.op != Op::Representation
        || view.args != std::slice::from_ref(&pack.ret)
        || view.ret != *ty
    {
        return None;
    }
    let mut slots = Vec::with_capacity(*n as usize);
    // Restrict the whole argument list to single-instruction producers.
    // In particular nothing between a load and the pack can change it.
    for arg in &args[args.len().checked_sub(*n as usize)?..] {
        slots.push(match arg {
            Get(k) if types.get(*k as usize) == Some(t.as_ref()) => Some(*k),
            Step::Call(c)
                if c.args.is_empty() && c.ret == **t && matches!(c.op, Op::Literal(_)) =>
            {
                None
            }
            _ => return None,
        });
    }
    Some((ty.clone(), slots))
}

fn original(rows: &Rows, code: &[Step], read: &Call) -> Option<u32> {
    let [.., Get(slot), Step::Call(index)] = code else {
        return None;
    };
    let (ty, sources) = rows.get(slot)?;
    let (Ty::Array(t, _), Op::Literal(k)) = (ty, &index.op) else {
        return None;
    };
    if index.ret != Ty::U32
        || !index.args.is_empty()
        || !matches!(&read.op,Op::Host(name) if name=="vec_get")
        || !matches!(read.args.as_slice(),[a,Ty::U32] if a==ty)
        || read.ret != **t
    {
        return None;
    }
    *sources.get(k.parse::<u32>().ok()? as usize)?
}

fn walk(code: &mut Code, rows: &mut Rows, types: &[Ty], space: &Space, root: bool) {
    if !root && rows.is_empty() {
        return;
    }
    for mut step in std::mem::take(code) {
        match &mut step {
            Set(slot) => {
                rows.remove(slot);
                for (_, sources) in rows.values_mut() {
                    for saved in sources.iter_mut() {
                        if *saved == Some(*slot) {
                            *saved = None;
                        }
                    }
                }
                // Immutable row reads already have direct offset loads.
                // Forward only from the original dominating assignment.
                if root && !space.snapshots.contains_key(slot) {
                    if let Some(row) = packed(code, types, *slot) {
                        rows.insert(*slot, row);
                    }
                }
            }
            Step::Call(read) => {
                if let Some(id) = original(rows, code, read) {
                    code.truncate(code.len() - 2);
                    step = Get(id);
                }
            }
            Step::If(a, b) => {
                let mut left = rows.clone();
                walk(a, &mut left, types, space, false);
                walk(b, rows, types, space, false);
                // A write in either arm ends the corresponding fact.
                rows.retain(|id, row| left.get(id) == Some(&*row));
            }
            Step::Block(body) => walk(body, rows, types, space, false),
            // A later iteration can observe any earlier write.
            Step::While(..) | Step::Bounded(..) => rows.clear(),
            _ => {}
        }
        code.push(step);
    }
}

pub(in crate::soroban) fn forward_rows(p: &mut Program) {
    fn candidate(m: &Method) -> bool {
        m.iteration.is_none()
            && m.sum_source.is_none()
            && m.locals.iter().any(|ty| matches!(ty, Ty::Array(..)))
            && m.code.windows(3).any(|w| {
                matches!(
                    w,
                    [
                        Step::Call(Call {
                            op: Op::Pack(_),
                            ..
                        }),
                        Step::Call(Call {
                            ret: Ty::Array(..),
                            ..
                        }),
                        Set(_)
                    ]
                )
            })
    }
    if !p.methods.iter().any(candidate) {
        return;
    }
    let (_, observers) = p.handle_graph();
    for (i, observed) in observers.into_iter().enumerate() {
        let m = &p.methods[i];
        if !observed && candidate(m) {
            // The general private plan is independent of the number of
            // reads. A vec_get reserves no storage and cannot enable it.
            let space = Space::plan(p, m);
            if space.enabled {
                let m = &mut p.methods[i];
                walk(&mut m.code, &mut Rows::new(), &m.locals, &space, true);
                let argc = p.defs.functions[&m.name].args.len();
                pairs::simplify(&space, m, argc);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/row_sources.rs"]
mod tests;
