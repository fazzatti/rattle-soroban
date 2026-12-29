//! Vec predicates operate on independent slots, never addresses. A kept
//! element is copied back only after the callback finishes. In dedup_by
//! the current element comes first and the previous survivor comes last.
use super::*;
use borrows::Place;
use iterators::Local;

impl Scope<'_> {
    pub(super) fn pop_if(&mut self, slot: u32, predicate: &E) -> Res<Expr> {
        let base = self.get(slot);
        let mut setup = vec![];
        let mut body = vec![];
        // Neither the subtraction nor the predicate runs on an empty Vec.
        let length = self.save(len(&base), &mut setup);
        let last = calc("-", length.clone(), num(1));
        let current = self.save_position(item(base.clone(), last.clone()), &mut body);
        self.loaned.insert(slot);
        let test = self.inline(
            predicate,
            vec![self.get(current)],
            &[1],
            Some(&Ty::Bool),
            Some(&mut setup),
            Some(Place::whole(current)),
        )?;
        self.loaned.remove(&slot);
        let remove = self.save(test, &mut body);
        let shorter = self
            .method(view(base.clone()), "pop_back", vec![], None)?
            .array_view(base.ty.clone());
        let changed = arrays::put(base.clone(), last, self.get(current));
        assign(&mut body, slot, select(remove.clone(), shorter, changed));
        let result = slices::checked(remove, self.get(current));
        let absent = outcomes::absent(None, &result.ty);
        Ok(append(
            setup,
            select(compare(">", length, num(0)), append(body, result), absent),
        ))
    }

    // Rust's dedup_by_key calls the same stateful key function twice per
    // comparison. Lower it once so both calls share any move captures.
    fn same_key(
        &mut self,
        current: u32,
        previous: u32,
        f: &E,
        setup: &mut Code,
        body: &mut Code,
    ) -> Res<Expr> {
        let key = self.inline(
            f,
            vec![self.get(current)],
            &[1],
            None,
            Some(setup),
            Some(Place::whole(current)),
        )?;
        let left = self.save(key.clone(), body);
        let updated = self.save(self.get(current), body);
        assign(body, current, self.get(previous));
        let right = self.save(key, body);
        assign(body, previous, self.get(current));
        assign(body, current, updated);
        self.arithmetic("==", left, right)
    }

    fn dedup_heap(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &syn::ExprMethodCall,
        limit: Option<u32>,
    ) -> Res<Expr> {
        let op = m.method.to_string();
        count(&op, m.args.len(), usize::from(op != "dedup"))?;
        let mut init = vec![];
        let source = self.save(self.get(slot), &mut init);
        let length = self.save(len(&source), &mut init);
        if limit == Some(0) {
            require(&mut init, compare("==", length.clone(), num(0)));
        }
        // Keep the previous survivor in a local until the next run starts.
        // The comparator may edit either input, including on equality.
        let mut run = vec![];
        let previous = self.save_position(item(source.clone(), num(0)), &mut run);
        let i = Local::new(self, num(1), &mut run);
        let mut body = vec![];
        let current = self.save_position(item(source, i.get()), &mut body);
        self.loaned.insert(slot);
        let same = if op == "dedup" {
            self.arithmetic("==", self.get(current), self.get(previous))?
        } else if op == "dedup_by_key" {
            self.same_key(current, previous, &m.args[0], &mut run, &mut body)?
        } else {
            self.inline_places(
                &m.args[0],
                vec![self.get(current), self.get(previous)],
                &[1, 1],
                Some(&Ty::Bool),
                Some(&mut run),
                &[(0, Place::whole(current)), (1, Place::whole(previous))],
            )?
        };
        self.loaned.remove(&slot);
        assign(&mut run, slot, empty(t));
        let flush = pushed(self.get(slot), self.get(previous));
        let mut distinct = vec![];
        assign(&mut distinct, slot, flush.clone());
        assign(&mut distinct, previous, self.get(current));
        distinct.extend(Expr::void().code);
        body.extend(same.code);
        body.push(Step::If(Expr::void().code, distinct));
        body.push(Step::Drop);
        body.extend(i.set(calc("+", i.get(), num(1))));
        body.extend(Expr::void().code);
        let test = compare("<", i.get(), length.clone());
        run.extend(expr::bounded(
            test.code,
            body,
            limit.map(|n| n.saturating_sub(1)),
        )?);
        run.push(Step::Drop);
        assign(&mut run, slot, flush);
        let work = append(run, Expr::void());
        Ok(append(
            init,
            select(compare(">", length, num(1)), work, Expr::void()),
        ))
    }

    pub(super) fn keep_elements(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &syn::ExprMethodCall,
        removed: Option<u32>,
        limit: Option<u32>,
    ) -> Res<Expr> {
        self.filter_elements(slot, t, m, removed, limit, None)
    }

    pub(super) fn filter_elements(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &syn::ExprMethodCall,
        removed: Option<u32>,
        limit: Option<u32>,
        first: Option<u32>,
    ) -> Res<Expr> {
        let op = m.method.to_string();
        if op.starts_with("dedup") {
            return self.dedup_heap(slot, t, m, limit);
        }
        let mut init = vec![];
        let mut body = vec![];
        let base = self.get(slot);
        let source = self.save(base.clone(), &mut init);
        let length = self.save(len(&source), &mut init);
        let index = Local::new(self, num(0), &mut init);
        let current = self.save_position(item(source, index.get()), &mut body);
        let i = usize::from(op == "extract_if" && !matches!(base.ty, Ty::HeapList(_)));
        count(&op, m.args.len(), i + 1)?;
        self.loaned.insert(slot);
        let test = self.inline(
            &m.args[i],
            vec![self.get(current)],
            &[1],
            Some(&Ty::Bool),
            Some(&mut init),
            (op != "retain").then(|| Place::whole(current)),
        )?;
        self.loaned.remove(&slot);
        if op == "extract_if" && removed.is_none() {
            // Dropping a lazy extraction constructs its callback but never
            // calls it. Setup may evaluate captured initializers.
            return Ok(append(init, Expr::void()));
        }
        if op == "retain" {
            // An immutable predicate leaves each accepted item unchanged.
            // Delete just the rejected items instead of rebuilding every prefix.
            let kept = Local::new(self, num(0), &mut init);
            let mut yes = kept.set(calc("+", kept.get(), num(1)));
            yes.extend(Expr::void().code);
            let mut no = vec![];
            if let Some(first) = first {
                assign(&mut no, first, calc("min", self.get(first), index.get()));
            }
            let (prefix, repr) = storage(&base);
            let shorter = host_expr(
                &format!("{prefix}_del"),
                vec![view(base.clone()), kept.get()],
                repr,
            );
            assign(&mut no, slot, shorter.array_view(base.ty));
            no.extend(Expr::void().code);
            body.extend(test.code);
            body.push(Step::If(yes, no));
            body.push(Step::Drop);
        } else {
            let initial = if matches!(base.ty, Ty::HeapDeque(_) | Ty::HeapList(_)) {
                empty(t).array_view(base.ty.clone())
            } else {
                empty(t)
            };
            assign(&mut init, slot, initial);
            let kept = pushed(base.clone(), self.get(current));
            let next = if let Some(dest) = removed {
                let mut export = vec![];
                assign(&mut export, dest, pushed(self.get(dest), self.get(current)));
                select(test, append(export, base), kept)
            } else {
                select(test, kept, base)
            };
            assign(&mut body, slot, next);
        }
        body.extend(index.set(calc("+", index.get(), num(1))));
        body.extend(Expr::void().code);
        let test = compare("<", index.get(), length);
        init.extend(expr::bounded(test.code, body, limit)?);
        Ok(Expr {
            ty: Ty::Void,
            code: init,
        })
    }
}
