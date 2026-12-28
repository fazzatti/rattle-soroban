//! Mutate only the destination. A separate source snapshot keeps every
//! ordinal stable even when an earlier item is removed or replaced.
use super::*;
use iterators::Local;

pub(super) struct Scan {
    source: Expr,
    end: Expr,
    index: Local,
}

impl Scan {
    pub(super) fn new(scope: &mut Scope<'_>, v: Expr, init: &mut Code) -> Self {
        let source = scope.save(v, init);
        let end = scope.save(len(&source), init);
        let index = Local::new(scope, num(0), init);
        Self { source, end, index }
    }

    pub(super) fn key(&self) -> Expr {
        key_at(&self.source, self.index.get())
    }

    fn val(&self) -> Expr {
        if matches!(self.source.ty, Ty::HeapSet(_)) {
            flag(true)
        } else {
            val_at(&self.source, self.index.get())
        }
    }

    pub(super) fn finish(self, init: &mut Code, mut body: Code, limit: Option<u32>) -> Res<()> {
        body.extend(self.index.set(calc("+", self.index.get(), num(1))));
        body.extend(Expr::void().code);
        let test = compare("<", self.index.get(), self.end);
        init.extend(expr::bounded(test.code, body, limit)?);
        init.push(Step::Drop);
        Ok(())
    }
}

impl Scope<'_> {
    pub(super) fn append_tree(&mut self, slot: u32, arg: &E, limit: Option<u32>) -> Res<Expr> {
        let mut code = vec![];
        let (other, source) = self.mutable_place(arg)?;
        if other.slot == slot {
            return Err("append needs a distinct source collection".into());
        }
        let base = self.get(slot);
        self.inference.constrain(&base, &source.ty);
        self.inference.constrain(&source, &base.ty);
        let scan = Scan::new(self, source.expect(&base.ty)?, &mut code);
        let mut body = vec![];
        assign(&mut body, slot, put(&base, scan.key(), scan.val()));
        // Moving the complete source needs no host writes when the
        // destination is empty. Enforce the same inspection bound.
        let mut moved = vec![];
        if let Some(bound) = limit {
            slices::require(&mut moved, compare("<=", scan.end.clone(), num(bound)));
        }
        assign(&mut moved, slot, scan.source.clone());
        let mut merged = vec![];
        scan.finish(&mut merged, body, limit)?;
        moved.extend(Expr::void().code);
        merged.extend(Expr::void().code);
        code.extend(compare("==", len(&base), num(0)).code);
        code.push(Step::If(moved, merged));
        code.push(Step::Drop);
        other.store(self, empty(&base.ty), &mut code);
        Ok(append(code, Expr::void()))
    }

    pub(super) fn split_tree(&mut self, slot: u32, arg: &E, limit: Option<u32>) -> Res<Expr> {
        let mut code = vec![];
        let base = self.get(slot);
        let key = self.tree_ref(arg, parts(&base.ty).0)?;
        let split = self.save(key, &mut code);
        let scan = Scan::new(self, base.clone(), &mut code);
        // Both outputs initially share the same immutable map. Remove
        // each key from just one side, without reading or repacking values.
        let dest = Local::new(self, base.clone(), &mut code);
        let mut body = vec![];
        let current = self.save(scan.key(), &mut body);
        body.extend(compare(">=", current.clone(), split).code);
        let mut moved = vec![];
        assign(&mut moved, slot, remove(&base, current.clone()));
        moved.extend(Expr::void().code);
        let mut stayed = dest.set(remove(&dest.get(), current));
        stayed.extend(Expr::void().code);
        body.push(Step::If(moved, stayed));
        body.push(Step::Drop);
        scan.finish(&mut code, body, limit)?;
        Ok(append(code, dest.get()))
    }

    pub(super) fn filter_tree(
        &mut self,
        slot: u32,
        f: &E,
        limit: Option<u32>,
        range: Option<&E>,
        output: Option<&Ty>,
    ) -> Res<Expr> {
        let mut code = vec![];
        let base = self.get(slot);
        self.loaned.insert(slot);
        let bounds = range
            .map(|r| self.key_bounds(&base, r, false, &mut code))
            .transpose()?;
        let scan = Scan::new(self, base.clone(), &mut code);
        let mut body = vec![];
        let key = self.save(scan.key(), &mut body);
        let mut inside = vec![];
        let map = matches!(base.ty, Ty::HeapMap(..));
        let mut inputs = vec![key.clone()];
        let current = if map {
            let pos = self.save_position(scan.val(), &mut inside);
            inputs.push(self.get(pos));
            Some(pos)
        } else {
            None
        };
        let depth = if map { &[1, 1][..] } else { &[1][..] };
        let predicate = self.inline(
            f,
            inputs,
            depth,
            Some(&Ty::Bool),
            Some(&mut code),
            current.map(borrows::Place::whole),
        )?;
        self.loaned.remove(&slot);
        if range.is_some() && output.is_none() {
            // Dropping an unconsumed ExtractIf observes range evaluation
            // and closure construction, but calls no predicate.
            return Ok(append(code, Expr::void()));
        }
        let mut discard = vec![];
        let mut keep = vec![];
        if let Some(pos) = current {
            assign(&mut keep, slot, put(&base, key.clone(), self.get(pos)));
        }
        let result = if let Some(t) = output {
            let data = current.map(|p| self.get(p));
            let (init, item) = if let Ty::HeapVec(elem) | Ty::HeapDeque(elem) = t {
                let mut initial = heap::empty(elem);
                if initial.ty != *t {
                    initial = initial.array_view(t.clone());
                }
                let dest = Local::new(self, initial, &mut code);
                let item = match data {
                    Some(v) => pack(key.clone(), v),
                    None => key.clone(),
                };
                let next = heap::pushed(dest.get(), item);
                (dest, next)
            } else {
                let dest = Local::new(self, empty(t), &mut code);
                let next = put(&dest.get(), key.clone(), data.unwrap_or_else(|| flag(true)));
                (dest, next)
            };
            discard.extend(init.set(item));
            init.get()
        } else {
            Expr::void()
        };
        assign(&mut discard, slot, remove(&base, key.clone()));
        discard.extend(Expr::void().code);
        keep.extend(Expr::void().code);
        inside.extend(predicate.code);
        inside.push(if range.is_some() {
            Step::If(discard, keep)
        } else {
            Step::If(keep, discard)
        });
        if let Some(bounds) = bounds {
            body.extend(bounds.includes(key).code);
            body.push(Step::If(inside, Expr::void().code));
        } else {
            body.extend(inside);
        }
        body.push(Step::Drop);
        scan.finish(&mut code, body, limit)?;
        Ok(append(code, result))
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn extract_tree(
        &mut self,
        slot: u32,
        m: &syn::ExprMethodCall,
        collect: Option<(&syn::ExprMethodCall, Option<&Ty>)>,
    ) -> Res<Expr> {
        self.writable(&m.receiver)?;
        count("extract_if", m.args.len(), 2)?;
        let (output, attrs) = if let Some((terminal, hint)) = collect {
            count("collect", terminal.args.len(), 0)?;
            let params = terminal
                .turbofish
                .as_ref()
                .map(|g| g.args.iter().collect::<Vec<_>>())
                .unwrap_or_default();
            let item = super::build::item_type(&self.locals[slot as usize]);
            let output = if let Some(ty) = super::build::target(self, &params, hint, &item)? {
                ty
            } else {
                self.collect_sequence(&params, hint, &item)?
            };
            (Some(output), &terminal.attrs)
        } else {
            (None, &m.attrs)
        };
        let limit = expr::loop_bound(attrs)?;
        let mut result =
            self.filter_tree(slot, &m.args[1], limit, Some(&m.args[0]), output.as_ref())?;
        self.write_back(slot, &mut result.code);
        Ok(result)
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn tree_relation(
        &mut self,
        m: &syn::ExprMethodCall,
    ) -> Res<Option<Expr>> {
        let op = m.method.to_string();
        if !matches!(op.as_str(), "is_disjoint" | "is_subset" | "is_superset")
            || m.turbofish.is_some()
        {
            return Ok(None);
        }
        let Some(slot) = self.tree_slot(&m.receiver) else {
            return Ok(None);
        };
        let base = self.get(slot);
        if !matches!(base.ty, Ty::HeapSet(_)) {
            return Ok(None);
        }
        self.available(slot)?;
        count(&op, m.args.len(), 1)?;
        let limit = expr::loop_bound(&m.attrs)?;
        let mut code = vec![];
        let first = self.save(base, &mut code);
        let other = self.tree_ref(&m.args[0], &first.ty)?;
        let second = self.save(other, &mut code);
        let (items, set) = if op == "is_superset" {
            (second, first)
        } else {
            (first, second)
        };
        let scan = Scan::new(self, items, &mut code);
        let result = Local::new(self, flag(true), &mut code);
        let matches = compare("==", has(&set, scan.key()), flag(op != "is_disjoint"));
        let body = result.set(select(result.get(), matches, flag(false)));
        scan.finish(&mut code, body, limit)?;
        Ok(Some(append(code, result.get())))
    }
}
