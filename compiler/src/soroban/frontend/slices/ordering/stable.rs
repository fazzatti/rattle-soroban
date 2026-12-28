//! Stable sorting uses a strict less-than comparison. Equal keys never
//! move past each other. Keep the small-array comparison schedule of
//! Rust 1.96 and share the same operation across bounded slice views.
use super::*;
use syn::ExprMethodCall as Call;

struct Plan {
    cmp: Comparison,
    cache: Option<(Local, Expr)>,
    limit: Option<u32>,
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn stable_sort(
        &mut self,
        base: &Expr,
        slot: u32,
        m: &Call,
        code: &mut Code,
    ) -> Res<Expr> {
        let op = m.method.to_string();
        let args = m.args.iter().collect::<Args>();
        let (elem, n) = base.ty.sequence().unwrap();
        let bound = expr::loop_bound(&m.attrs)?;
        if let Some(limit) = bound {
            require(code, compare("<=", len(base), num(limit)));
        }
        self.loaned.insert(slot);
        let mut cache = None;
        let cmp = if op == "sort_by_cached_key" {
            count(&op, args.len(), 1)?;
            let input = Local::fresh(self, elem.clone());
            let extract =
                self.callback_with_setup(args[0], vec![input.get()], &[1], None, Some(code))?;
            order::comparable(&extract.ty)?;
            let a = Local::fresh(self, extract.ty.clone());
            let b = Local::fresh(self, extract.ty.clone());
            let swap = self.ordered_before(a.get(), b.get(), false)?;
            cache = Some((input, extract));
            Comparison { a, b, swap }
        } else {
            self.comparator(elem, &op, &args, code)?
        };
        self.loaned.remove(&slot);
        if n <= 20 && cache.is_none() {
            return self.sorted(base, slot, &cmp, None, code);
        }
        let limit = bound.or((n <= 20).then_some(n));
        self.stable_walk(base, slot, Plan { cmp, cache, limit }, code)
    }

    // Compute cached keys left-to-right once, before moving any item.
    // The enclosing branch skips the entire pass on an empty or singleton
    // slice. This matters for stateful callbacks, including move captures.
    fn stable_walk(&mut self, base: &Expr, slot: u32, plan: Plan, code: &mut Code) -> Res<Expr> {
        let Plan {
            cmp: Comparison { a, b, swap },
            cache,
            limit,
        } = plan;
        let n = self.save(len(base), code);
        let mut work = vec![];
        let keys = if let Some((input, extract)) = cache {
            let keys = Local::new(self, heap::empty(&extract.ty), &mut work);
            let index = Local::new(self, num(0), &mut work);
            let mut body = input.set(item(base.clone(), index.get()));
            body.extend(keys.set(heap::pushed(keys.get(), extract)));
            body.extend(index.set(calc("+", index.get(), num(1))));
            body.extend(Expr::void().code);
            work.extend(expr::bounded(
                compare("<", index.get(), n.clone()).code,
                body,
                limit,
            )?);
            work.push(Step::Drop);
            Some(keys)
        } else {
            None
        };

        let outer = Local::new(self, num(1), &mut work);
        let mut row = vec![];
        let pos = Local::new(self, outer.get(), &mut row);
        let pivot = self.save(item(base.clone(), pos.get()), &mut row);
        let column = keys.as_ref().map_or_else(|| base.clone(), Local::get);
        let first = if keys.is_some() {
            item(column.clone(), pos.get())
        } else {
            pivot.clone()
        };
        row.extend(a.set(first));

        // Walk the prefix right-to-left until the new key is no longer
        // strictly smaller. Keep the value and its cached key together.
        let left = calc("-", pos.get(), num(1));
        let load = b.set(item(column, left.clone()));
        let shift = select(
            compare(">", pos.get(), num(0)),
            pattern::append(load, swap),
            flag(false),
        );
        let previous = if keys.is_some() {
            item(base.clone(), left.clone())
        } else {
            b.get()
        };
        let mut move_right = vec![];
        assign(
            &mut move_right,
            slot,
            arrays::put(base.clone(), pos.get(), previous),
        );
        if let Some(keys) = &keys {
            move_right.extend(keys.set(arrays::put(keys.get(), pos.get(), b.get())));
        }
        move_right.extend(pos.set(left));
        move_right.extend(Expr::void().code);
        let bound = limit.map(|n| n.saturating_sub(1));
        row.extend(expr::bounded(shift.code, move_right, bound)?);
        row.push(Step::Drop);
        assign(&mut row, slot, arrays::put(base.clone(), pos.get(), pivot));
        if let Some(keys) = keys {
            row.extend(keys.set(arrays::put(keys.get(), pos.get(), a.get())));
        }
        row.extend(outer.set(calc("+", outer.get(), num(1))));
        row.extend(Expr::void().code);
        work.extend(expr::bounded(
            compare("<", outer.get(), n.clone()).code,
            row,
            bound,
        )?);
        work.push(Step::Drop);
        code.extend(when(compare(">", n, num(1)), work));
        Ok(base.clone())
    }
}
