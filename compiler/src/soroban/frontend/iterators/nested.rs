//! Pull from one inner traversal at a time. The next inner value is
//! constructed only when the preceding one runs dry. A cycle snapshots
//! initialized private state instead of reevaluating its source.
use super::*;
use pull::flag;

impl Traversal {
    pub(super) fn cycle(
        mut self,
        scope: &mut Scope<'_>,
        base: u32,
        limit: Option<u32>,
    ) -> Res<Self> {
        let size = self.size.take().map(|s| Size::Cycle(Box::new(s)));
        let mut init = vec![];
        let source = self.pull(scope, &mut init, limit)?;
        if expr::cost(&source.ready.code) > 8192 {
            return Err("cycle expands to too many instructions".into());
        }
        // Source handles and the traversal state all have linear outer
        // initializers. Do not rewind ordinary assignments in the caller.
        let slots = init
            .iter()
            .filter_map(|step| match step {
                Step::Set(i) if *i >= base => Some(*i),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        let mut rewind = vec![];
        for slot in slots {
            let initial = scope.save(scope.get(slot), &mut init);
            slices::assign(&mut rewind, slot, initial);
        }
        let test = select(
            source.ready.clone(),
            flag(true),
            pattern::append(rewind, source.ready),
        );
        Ok(Self {
            init,
            test,
            body: vec![],
            advance: vec![],
            size,
            limit,
            item: Some(source.value),
            place: None,
            depth: source.depth,
        })
    }

    pub(super) fn flat(
        mut self,
        scope: &mut Scope<'_>,
        m: &MethodCall,
        limit: Option<u32>,
        backwards: bool,
    ) -> Res<Self> {
        if m.turbofish.is_some()
            || m.args.len() != usize::from(m.method == "flat_map")
            || self.place.is_some()
        {
            return Err("use flatten() or flat_map(f) with owned or shared items".into());
        }
        let mut range = None;
        if let Some(f) = m.args.first() {
            let mut callback = f.clone();
            if let E::Closure(op) = &mut callback {
                if let E::Range(span) = strip_parens(&op.body) {
                    let (Some(start), Some(end)) = (&span.start, &span.end) else {
                        return Err("flat_map range needs both endpoints".into());
                    };
                    range = Some(matches!(span.limits, syn::RangeLimits::Closed(_)));
                    *op.body = syn::parse_quote!((#start,#end));
                }
            }
            self.item = Some(scope.callback_with_setup(
                &callback,
                vec![self.item.take().unwrap()],
                &[self.depth],
                None,
                Some(&mut self.init),
            )?);
            self.depth = 0;
        }
        if let Some((item, _)) = outcomes::parts(&self.item.as_ref().unwrap().ty) {
            let ty = item.clone();
            let src = scope.save(self.item.take().unwrap(), &mut self.body);
            self.body.extend(unless(outcomes::present(&src), vec![], 0));
            self.item = Some(outcomes::get(&src, &ty));
            self.size = self.size.take().map(|s| Size::Filter(Box::new(s)));
            return Ok(self);
        }
        let outer = self.limit;
        let size = self.size.take();
        let mut init = vec![];
        let source = self.pull(scope, &mut init, limit)?;
        let (inner, nonempty) = if let Some(inclusive) = range {
            let first = scope.project(source.value.clone(), "0".into())?;
            let last = scope.project(source.value, "1".into())?;
            (
                Self::spans(scope, first, last, inclusive, None, backwards, None)?,
                false,
            )
        } else {
            let len = source.value.ty.array().map(|(_, n)| n);
            let depth = usize::from(source.depth > 0 && source.value.ty.sequence().is_some());
            let index = Local::fresh(scope, Ty::U32);
            let mut start = index.set(number(0));
            let len_expr = scope.method(source.value.clone(), "len", vec![], Some(&Ty::U32))?;
            let end = scope.save(len_expr, &mut start);
            let test = predicate("<", index.get(), end.clone());
            let pos = if backwards {
                binary(
                    "-",
                    binary("-", end, index.get(), Ty::U32),
                    number(1),
                    Ty::U32,
                )
            } else {
                index.get()
            };
            let mut body = vec![];
            let item = scope.iteration_item(source.value, pos, &mut body)?;
            (
                Self {
                    init: start,
                    test,
                    body,
                    advance: index.change("+"),
                    size: None,
                    limit: len,
                    item: Some(item),
                    place: None,
                    depth,
                },
                len.is_some_and(|n| n > 0),
            )
        };
        let bound = limit.or_else(|| outer?.checked_mul(inner.limit?).filter(|n| *n <= 64));
        let live = Local::new(scope, flag(false), &mut init);
        let mut acquire = live.set(flag(false));
        if nonempty {
            let mut fresh = inner.init;
            fresh.extend(live.set(flag(true)));
            fresh.extend(Expr::void().code);
            acquire.extend(source.ready.code);
            acquire.push(Step::If(fresh, Expr::void().code));
        } else {
            let mut fresh = inner.init;
            let mut found = live.set(flag(true));
            found.extend(Expr::void().code);
            found.push(Step::Leave(0));
            fresh.extend(inner.test.code.clone());
            fresh.push(Step::If(found, Expr::void().code));
            acquire.extend(scoped(bounded(source.ready.code, fresh, outer.or(limit))?));
        }
        acquire.push(Step::Drop);
        let ready = select(live.get(), inner.test, flag(false));
        let test = select(ready, flag(true), pattern::append(acquire, live.get()));
        let advance = if control::reaches(&inner.advance, 0) {
            // A closed range ending at MAX exhausts its own cursor.
            // Only the outer iterator's exhaustion terminates flatten.
            let mut inc = live.set(flag(false));
            inc.extend(inner.advance);
            inc.extend(live.set(flag(true)));
            inc.extend(Expr::void().code);
            let mut advance = scoped(inc);
            advance.push(Step::Drop);
            advance
        } else {
            inner.advance
        };
        Ok(Self {
            init,
            test,
            body: inner.body,
            advance,
            size: size.map(|s| Size::Flatten(Box::new(s), inner.limit)),
            limit: bound,
            item: inner.item,
            place: None,
            depth: inner.depth,
        })
    }
}
