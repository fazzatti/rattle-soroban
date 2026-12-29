//! A lazy second iterator advances only when the consumer asks for an
//! item. Its private break and continue edges must never escape into the
//! consumer. This matters for filtered input, inclusive maxima and nested
//! short-circuiting callbacks.
use super::*;

pub(super) struct Pull {
    pub slot: u32,
    pub ready: Expr,
    pub value: Expr,
    pub depth: usize,
}

pub(super) fn flag(v: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(v))
}

impl Traversal {
    /// A pull sets ready iff it produced an item. The result slot is
    /// meaningful only on that path. Once exhausted, subsequent pulls
    /// return false without touching the source or evaluating a callback.
    pub(super) fn pull(
        mut self,
        scope: &mut Scope<'_>,
        init: &mut Code,
        limit: Option<u32>,
    ) -> Res<Pull> {
        if self.place.is_some() {
            return Err("map a mutable iterator to owned values before combining iterators".into());
        }
        init.append(&mut self.init);
        let item = self.item.take().unwrap();
        let skips = control::reaches(&self.body, 0);
        if !skips && !control::reaches(&self.advance, 0) {
            // Straight-line sources have a monotone exhaustion test.
            // Advancing an internal cursor cannot affect a saved item.
            let slot = scope.locals.len() as u32;
            let value = scope.save(item, &mut self.body);
            self.body.append(&mut self.advance);
            let yielded = pattern::append(self.body, flag(true));
            return Ok(Pull {
                slot,
                ready: select(self.test, yielded, flag(false)),
                value,
                depth: self.depth,
            });
        }
        let done = Local::new(scope, flag(false), init);
        let ready = Local::fresh(scope, Ty::Bool);
        let mut code = ready.set(flag(false));
        let mut next = done.set(flag(true));
        let slot = scope.locals.len() as u32;
        let value = scope.save(item, &mut self.body);
        self.body.extend(ready.set(flag(true)));
        self.body.extend(Expr::void().code);
        let mut step = scoped(self.body);
        step.push(Step::Drop);
        // An inclusive endpoint exits from advance. It has yielded the
        // last item, so leave done set even though ready is also true.
        step.append(&mut self.advance);
        if skips {
            let mut take = done.set(flag(false));
            take.extend(Expr::void().code);
            take.push(Step::Leave(0));
            step.extend(ready.get().code);
            step.push(Step::If(take, Expr::void().code));
            next.extend(scoped(bounded(self.test.code, step, self.limit.or(limit))?));
        } else {
            step.extend(done.set(flag(false)));
            step.extend(Expr::void().code);
            next.extend(self.test.code);
            next.push(Step::If(scoped(step), Expr::void().code));
        }
        code.extend(done.get().code);
        code.push(Step::If(Expr::void().code, next));
        code.push(Step::Drop);
        Ok(Pull {
            slot,
            ready: pattern::append(code, ready.get()),
            value,
            depth: self.depth,
        })
    }

    // Stop after the first unequal pair, consuming one extra element
    // from the longer iterator only when the shorter is a prefix.
    pub(super) fn lexical(
        mut self,
        scope: &mut Scope<'_>,
        m: &MethodCall,
        left: Expr,
        limit: Option<u32>,
    ) -> Res<Expr> {
        let id = m.method.to_string();
        count(&id, m.args.len(), 1)?;
        let source = &m.args[0];
        let pipe = Pipeline::parse(scope, source).unwrap_or(Pipeline {
            source,
            fallible: false,
            by_ref: None,
            adapters: vec![],
        });
        let other = pipe.start(scope, None, false, None)?;
        let right = other.pull(scope, &mut self.init, limit)?;
        if left.ty != right.value.ty
            || self.depth != right.depth
            || scope.pair_depths(&left) != scope.pair_depths(&right.value)
        {
            return Err("compare iterators with matching item types".into());
        }
        let equal = || order::value(0);
        let greater = || order::value(1);
        let less = || order::value(-1);
        let compare = if matches!(id.as_str(), "eq" | "ne") {
            select(predicate("==", left, right.value), equal(), greater())
        } else {
            order::comparable(&left.ty)?;
            order::cmp(left, right.value)
        };
        let result = Local::new(scope, equal(), &mut self.init);
        let mut tail = result.set(select(right.ready.clone(), compare, greater()));
        tail.extend(unless(predicate("==", result.get(), equal()), vec![], 1));
        tail.extend(Expr::void().code);
        let extra = select(right.ready, less(), equal());
        let cmp = select(predicate("==", result.get(), equal()), extra, result.get());
        let out = match id.as_str() {
            "cmp" => cmp,
            "partial_cmp" => terminal::some(cmp),
            op => predicate(
                match op {
                    "eq" => "==",
                    "ne" => "!=",
                    "lt" => "<",
                    "le" => "<=",
                    "gt" => ">",
                    _ => ">=",
                },
                cmp,
                equal(),
            ),
        };
        self.finish(tail, out)
    }

    // Align the tails of two double-ended iterators before either
    // retained element is requested. Moving this into init would make
    // callbacks observable through a subsequent take(0).
    fn reverse_zip(
        self,
        scope: &mut Scope<'_>,
        right: Self,
        size: Option<Size>,
        limit: Option<u32>,
    ) -> Res<Self> {
        let x = Size::length(&self.size, scope)?;
        let y = Size::length(&right.size, scope)?;
        let (cap_x, cap_y) = (self.limit.or(limit), right.limit.or(limit));
        let mut init = vec![];
        let a = self.pull(scope, &mut init, limit)?;
        let b = right.pull(scope, &mut init, limit)?;
        let x = scope.save(x, &mut init);
        let y = scope.save(y, &mut init);
        let keep = scope.save(binary("min", x.clone(), y.clone(), Ty::U32), &mut init);
        let mut align = vec![];
        for (count, p, cap) in [(x, &a, cap_x), (y, &b, cap_y)] {
            let excess = binary("-", count, keep.clone(), Ty::U32);
            let left = Local::new(scope, excess, &mut init);
            let test = predicate(">", left.get(), number(0));
            let mut body = left.change("-");
            body.extend(Expr::call(Op::Assert, vec![p.ready.clone()], Ty::Void).code);
            align.extend(bounded(test.code, body, cap)?);
            align.push(Step::Drop);
        }
        let test = pattern::append(align, select(a.ready, b.ready, flag(false)));
        let mut body = vec![];
        let item = scope.pair_value(a.value, b.value, [a.depth, b.depth], &mut body);
        Ok(Self {
            init,
            test,
            body,
            advance: vec![],
            size,
            limit: cap_x.or(cap_y),
            item: Some(item),
            place: None,
            depth: 0,
        })
    }

    pub(super) fn combine(
        mut self,
        scope: &mut Scope<'_>,
        m: &MethodCall,
        limit: Option<u32>,
        backwards: bool,
    ) -> Res<Self> {
        if m.args.len() != 1 || m.turbofish.is_some() || self.place.is_some() {
            return Err(format!(
                "{} needs one iterable and owned or shared items",
                m.method
            ));
        }
        let source = &m.args[0];
        let other = Pipeline::parse(scope, source).unwrap_or(Pipeline {
            source,
            fallible: false,
            by_ref: None,
            adapters: vec![],
        });
        let right = other.start(scope, None, backwards, None)?;
        let size = Size::combine(&self, &right, m.method == "zip");
        if m.method == "zip" {
            if backwards {
                return self.reverse_zip(scope, right, size, limit);
            }
            self.size = size;
            // Evaluate the left item even when the right side has ended.
            // No side effects on the right after the left side ends.
            let left = scope.save(self.item.take().unwrap(), &mut self.body);
            let right = right.pull(scope, &mut self.init, limit)?;
            self.body.extend(unless(right.ready, vec![], 1));
            let parts = [self.depth, right.depth];
            self.item = Some(scope.pair_value(left, right.value, parts, &mut self.body));
            self.depth = 0;
            return Ok(self);
        }

        let combined = limit.or_else(|| self.limit?.checked_add(right.limit?).filter(|n| *n <= 64));
        let mut init = vec![];
        let a = self.pull(scope, &mut init, limit)?;
        let b = right.pull(scope, &mut init, limit)?;
        let (a, b) = if backwards { (b, a) } else { (a, b) };
        let refs = scope.pair_depths(&a.value);
        if a.value.ty != b.value.ty || a.depth != b.depth || refs != scope.pair_depths(&b.value) {
            return Err("chain requires matching iterator item types".into());
        }
        let first = Local::fresh(scope, Ty::Bool);
        let save = first.set(a.ready);
        let test = pattern::append(save, select(first.get(), flag(true), b.ready));
        let mut item = select(first.get(), a.value, b.value);
        let mut body = vec![];
        if let Some(parts) = refs {
            scope
                .tuple_refs
                .insert(scope.locals.len() as u32, parts.to_vec());
            item = scope.save(item, &mut body);
        }
        Ok(Self {
            init,
            test,
            body,
            advance: vec![],
            limit: combined,
            size,
            item: Some(item),
            place: None,
            depth: a.depth,
        })
    }
}
