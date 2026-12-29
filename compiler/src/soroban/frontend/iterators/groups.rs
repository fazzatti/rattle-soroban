//! Predicate-driven slices. Scan one boundary only when the next
//! item is requested. Forward and backward scans always pass an adjacent
//! pair to chunk_by in its original left-to-right order.
use super::*;
use arrays::{item, len};
use pull::flag;
use slices::{calc, num, segment};

pub(super) fn source(m: &MethodCall) -> bool {
    matches!(
        m.method.to_string().as_str(),
        "split"
            | "split_mut"
            | "rsplit"
            | "rsplit_mut"
            | "splitn"
            | "splitn_mut"
            | "rsplitn"
            | "rsplitn_mut"
            | "split_inclusive"
            | "split_inclusive_mut"
            | "chunk_by"
            | "chunk_by_mut"
    )
}

impl Traversal {
    pub(super) fn groups(
        scope: &mut Scope<'_>,
        m: &MethodCall,
        limit: Option<u32>,
        backwards: bool,
    ) -> Res<Self> {
        let id = m.method.to_string();
        let rev = id.starts_with('r') ^ backwards;
        let group = id.starts_with("chunk_by");
        let inclusive = id.starts_with("split_inclusive");
        let counted = id.contains("splitn");
        let empty_parts = !inclusive && !group;
        if m.turbofish.is_some() || (counted && backwards) {
            return Err(
                "use an inferred forward splitn iterator or choose rsplitn to start at the end"
                    .into(),
            );
        }
        count(&id, m.args.len(), 1 + usize::from(counted))?;
        let mut init = vec![];
        let (input, owner) = scope.slice_source(m, id.ends_with("_mut"), &mut init)?;
        if matches!(input.ty, Ty::Text(_)) {
            return Self::fields(scope, m, limit, backwards, input, init);
        }
        let (_, cap) = input.ty.sequence().unwrap();
        let end = scope.save(len(&input), &mut init);
        let remaining = if counted {
            let n = scope.expr(&m.args[0], Some(&Ty::U32))?;
            Some(Local::new(scope, n, &mut init))
        } else {
            None
        };
        let first = if rev { end.clone() } else { num(0) };
        let last = if rev { num(0) } else { end.clone() };
        let op = if rev { "-" } else { "+" };
        let before = |x| predicate(if rev { ">" } else { "<" }, x, last.clone());
        let step = |x| calc(op, x, num(1));
        let cursor = Local::new(scope, first, &mut init);
        let more = empty_parts.then(|| Local::new(scope, flag(true), &mut init));
        let mut test = match &more {
            Some(open) => open.get(),
            None => before(cursor.get()),
        };
        let high = if empty_parts {
            calc("+", end.clone(), num(1))
        } else {
            end
        };
        let low = if empty_parts {
            num(1)
        } else {
            select(predicate("==", high.clone(), num(0)), num(0), num(1))
        };
        let mut size = Size::Between(low, high);
        if let Some(n) = &remaining {
            test = select(predicate(">", n.get(), num(0)), test, flag(false));
            size = Size::Take(Box::new(size), n.get());
        }

        // An inclusive match terminates its own run. Its rightmost
        // element need not be tested again by the reverse scan.
        let mut start = if group || (rev && inclusive) {
            step(cursor.get())
        } else {
            cursor.get()
        };
        if let Some(n) = &remaining {
            start = select(predicate("==", n.get(), num(1)), last.clone(), start);
        }
        let mut body = vec![];
        let q = Local::new(scope, start, &mut body);
        let at = |i| item(input.clone(), i);
        let left = || calc("-", q.get(), num(1));
        let values = if group {
            vec![at(left()), at(q.get())]
        } else if rev {
            vec![at(left())]
        } else {
            vec![at(q.get())]
        };
        let keep = scope.callback_with_setup(
            m.args.last().unwrap(),
            values,
            &[1, 1],
            Some(&Ty::Bool),
            Some(&mut init),
        )?;
        // chunk_by stops on the first nonmatching pair. A split
        // stops on the first matching separator. Evaluate only once.
        let mut scan = exit_on(keep, !group, vec![], 0);
        scan.extend(q.change(op));
        scan.extend(Expr::void().code);
        let inner = (cap <= 64).then_some(cap).or(limit);
        body.extend(scoped(bounded(before(q.get()).code, scan, inner)?));
        body.push(Step::Drop);
        let found = before(q.get());
        let after = select(found.clone(), step(q.get()), q.get());
        let mut advance = vec![];
        let edge = if let Some(open) = more {
            advance.extend(open.set(found));
            advance.extend(cursor.set(after));
            q.get()
        } else {
            let edge = if inclusive && !rev { after } else { q.get() };
            let edge = scope.save(edge, &mut body);
            advance.extend(cursor.set(edge.clone()));
            edge
        };
        if let Some(n) = remaining {
            advance.extend(n.change("-"));
        }
        let (lo, hi) = if rev {
            (edge, cursor.get())
        } else {
            (cursor.get(), edge)
        };
        let lo = scope.save_position(lo, &mut body);
        let hi = scope.save_position(hi, &mut body);
        let item = segment(&input, scope.get(lo), scope.get(hi));
        let max = cap.saturating_add(u32::from(empty_parts));
        Ok(Self {
            init,
            test,
            body,
            advance,
            item: Some(item),
            place: owner.map(|slot| borrows::Place::window(slot, lo, hi)),
            size: Some(size),
            depth: 1,
            limit: limit.or_else(|| (max <= 64).then_some(max)),
        })
    }
}
