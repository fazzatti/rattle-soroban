//! Named ranges expose their current endpoints. Advance private locals
//! before handing an item to a callback so a break keeps both ends
//! consistent. An inclusive final item consumes a distinct exhausted bit.
use super::*;
use pull::flag;
use std::{cell::Cell, rc::Rc};

pub(in crate::soroban::frontend) struct Span {
    start: Option<Local>,
    end: Option<Local>,
    mutable: bool,
    moved: Cell<bool>,
    closed: bool,
    pointer: bool,
    exhausted: Option<Local>,
    limit: Option<u32>,
}

pub(super) fn named(scope: &Scope<'_>, e: &E) -> Option<Rc<Span>> {
    match scope.handles.get(&path(e).ok()?)? {
        sdk::Handle::RangeState(span) => Some(span.clone()),
        _ => None,
    }
}

pub(super) enum Input<'a> {
    Literal(&'a syn::ExprRange),
    Inclusive(&'a syn::ExprCall, &'a syn::PathSegment),
    Saved(Rc<Span>),
    Cloned(Rc<Span>, &'a MethodCall),
}

pub(super) enum Access {
    Read,
    Advance,
    Take,
}

fn range_type(path: &syn::Path) -> bool {
    let mut parts = path.segments.iter().map(|part| &part.ident);
    match path.segments.len() {
        1 => true,
        3 => {
            parts.next().is_some_and(|p| p == "core" || p == "std")
                && parts.next().is_some_and(|p| p == "ops")
        }
        _ => false,
    }
}

fn parameter(scope: &Scope<'_>, part: &syn::PathSegment) -> Res<(Option<Ty>, bool)> {
    if let syn::PathArguments::AngleBracketed(args) = &part.arguments {
        if let Some(syn::GenericArgument::Type(t)) =
            args.args.first().filter(|_| args.args.len() == 1)
        {
            if !matches!(t, syn::Type::Infer(_)) {
                return Ok((Some(scope.local_type(t)?), scope.pointer_annotation(t)));
            }
        } else {
            return Err("expected one range endpoint type".into());
        }
    }
    Ok((None, false))
}

impl<'a> Input<'a> {
    pub(super) fn read(scope: &Scope<'_>, e: &'a E) -> Option<Self> {
        match strip_parens(e) {
            E::Range(r) => Some(Self::Literal(r)),
            E::Call(c) => {
                let E::Path(p) = &*c.func else { return None };
                let mut path = p.path.clone();
                if path.segments.pop()?.into_value().ident != "new" || !range_type(&path) {
                    return None;
                }
                let ty = p.path.segments.iter().rev().nth(1)?;
                (ty.ident == "RangeInclusive").then_some(Self::Inclusive(c, ty))
            }
            E::MethodCall(m) if m.method == "clone" => {
                Some(Self::Cloned(named(scope, strip_parens(&m.receiver))?, m))
            }
            p => named(scope, p).map(Self::Saved),
        }
    }

    pub(super) fn capture(
        self,
        scope: &mut Scope<'_>,
        hint: Option<&Ty>,
        access: Access,
        init: &mut Code,
    ) -> Res<Rc<Span>> {
        match self {
            Self::Saved(s) => {
                s.access(access)?;
                Ok(s)
            }
            Self::Cloned(s, m) => {
                count("range clone", m.args.len(), 0)?;
                s.access(Access::Read)?;
                Ok(Rc::new(s.snapshot(scope, init)))
            }
            Self::Inclusive(c, ty) => {
                count("RangeInclusive::new", c.args.len(), 2)?;
                let (explicit, pointer) = parameter(scope, ty)?;
                let hint = explicit.as_ref().or(hint);
                Span::new(
                    scope,
                    Some(&c.args[0]),
                    Some(&c.args[1]),
                    true,
                    hint,
                    pointer,
                    init,
                )
            }
            Self::Literal(r) => Span::new(
                scope,
                r.start.as_deref(),
                r.end.as_deref(),
                matches!(r.limits, syn::RangeLimits::Closed(_)),
                hint,
                false,
                init,
            ),
        }
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn bind_span(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let Some(init) = &local.init else {
            return Ok(false);
        };
        let Some(input) = Input::read(self, &init.expr) else {
            return self.bind_slice_pair(local, init, code);
        };
        let (pat, decl) = match &local.pat {
            syn::Pat::Type(t) => (&*t.pat, Some(&*t.ty)),
            pat => (pat, None),
        };
        let syn::Pat::Ident(id) = pat else {
            return Err("bind a range to a name".into());
        };
        let key = id.ident.to_string();
        if id.by_ref.is_some()
            || id.subpat.is_some()
            || key == "result"
            || self.env == Some(&key)
            || self.defs.storage.contains_key(&key)
            || init.diverge.is_some()
        {
            return Err("bind a range to a fresh name".into());
        }
        let (declared, (ty, pointer)) = match decl {
            Some(syn::Type::Path(t)) if range_type(&t.path) => {
                let part = t.path.segments.last().unwrap();
                (Some(part.ident.to_string()), parameter(self, part)?)
            }
            None | Some(syn::Type::Infer(_)) => (None, (None, false)),
            _ => return Err("expected a range type".into()),
        };
        // A saved one-sided range has no second endpoint from which
        // to infer an integer width. Reuse the local inference pass so
        // a later SDK slice can constrain an unsuffixed literal.
        let pending = match &input {
            Input::Literal(r) if ty.is_none() => r
                .start
                .as_deref()
                .xor(r.end.as_deref())
                .and_then(|e| self.inference.binding(pat, e)),
            _ => None,
        };
        let hint = ty.as_ref().or_else(|| pending.as_ref()?.1.as_ref());
        let s = input.capture(self, hint, Access::Take, code)?;
        let mut s = Rc::try_unwrap(s).unwrap_or_else(|original| original.snapshot(self, code));
        if let Some((site, None)) = pending {
            let v = s.start.as_ref().or(s.end.as_ref()).unwrap();
            self.inference.record(v.index, site, &v.ty);
        }
        s.pointer |= pointer;
        if declared.is_some_and(|n| n != s.name())
            || ty.as_ref().is_some_and(|t| {
                s.start
                    .as_ref()
                    .or(s.end.as_ref())
                    .is_none_or(|v| v.ty != *t)
            })
        {
            return Err(format!(
                "range declaration must match {} and its endpoint type",
                s.name()
            ));
        }
        s.mutable = id.mutability.is_some();
        self.names.remove(&key);
        self.handles
            .insert(key, sdk::Handle::RangeState(Rc::new(s)));
        Ok(true)
    }
}

pub(super) fn limit(start: &E, end: &E, closed: bool) -> Option<u32> {
    let (a, b) = (signed_literal(start)?, signed_literal(end)?);
    let n = if b < a {
        0
    } else {
        b.checked_sub(a)?.checked_add(i128::from(closed))?
    };
    (n <= 64).then_some(n as u32)
}

impl Span {
    fn name(&self) -> &'static str {
        match (&self.start, &self.end, self.closed) {
            (Some(_), Some(_), true) => "RangeInclusive",
            (Some(_), Some(_), false) => "Range",
            (None, Some(_), true) => "RangeToInclusive",
            (None, Some(_), false) => "RangeTo",
            (Some(_), None, _) => "RangeFrom",
            (None, None, _) => "RangeFull",
        }
    }

    fn endpoint(scope: &mut Scope<'_>, value: Expr, code: &mut Code) -> Local {
        let source = match value.code.as_slice() {
            [Step::Get(i)] => Some(*i),
            _ => None,
        };
        let local = Local::new(scope, value, code);
        if let Some(i) = source {
            scope.inference.copy_binding(i, local.index);
        }
        local
    }

    fn snapshot(&self, scope: &mut Scope<'_>, code: &mut Code) -> Self {
        let mut copy = |s: &Option<Local>| s.as_ref().map(|v| Self::endpoint(scope, v.get(), code));
        Self {
            start: copy(&self.start),
            end: copy(&self.end),
            exhausted: copy(&self.exhausted),
            closed: self.closed,
            pointer: self.pointer,
            limit: self.limit,
            mutable: true,
            moved: Cell::new(false),
        }
    }

    fn access(&self, access: Access) -> Res<()> {
        if self.moved.get() {
            return Err("this range has already been moved".into());
        }
        if self.start.is_some() {
            match access {
                Access::Advance if !self.mutable => {
                    return Err("advance a named range through a mutable binding".into())
                }
                Access::Take => self.moved.set(true),
                _ => {}
            }
        }
        Ok(())
    }

    fn new(
        scope: &mut Scope<'_>,
        start: Option<&E>,
        end: Option<&E>,
        closed: bool,
        hint: Option<&Ty>,
        pointer: bool,
        init: &mut Code,
    ) -> Res<Rc<Self>> {
        let limit = start.zip(end).and_then(|(a, b)| limit(a, b, closed));
        let pointer = pointer
            || start
                .into_iter()
                .chain(end)
                .any(|e| scope.pointer_endpoint(e));
        let (lo, hi) = match (start, end) {
            (Some(a), Some(b)) if hint.is_none() => {
                let (lo, hi) = endpoints(scope, a, b)?;
                (Some(lo), Some(hi))
            }
            _ => (
                start.map(|a| scope.expr(a, hint)).transpose()?,
                end.map(|b| scope.expr(b, hint)).transpose()?,
            ),
        };
        let start = lo.map(|v| Self::endpoint(scope, v, init));
        let end = hi.map(|v| Self::endpoint(scope, v, init));
        let exhausted = (closed && start.is_some()).then(|| Local::new(scope, flag(false), init));
        Ok(Rc::new(Self {
            start,
            end,
            closed,
            pointer,
            exhausted,
            limit,
            mutable: true,
            moved: Cell::new(false),
        }))
    }

    fn live(&self, condition: Expr) -> Expr {
        match &self.exhausted {
            Some(done) => select(done.get(), flag(false), condition),
            None => condition,
        }
    }

    fn nonempty(&self, scope: &mut Scope<'_>) -> Res<Expr> {
        let (Some(start), Some(end)) = (&self.start, &self.end) else {
            return Err("is_empty requires a finite range".into());
        };
        let cmp =
            scope.range_compare(if self.closed { "<=" } else { "<" }, start.get(), end.get())?;
        Ok(self.live(cmp))
    }

    pub(super) fn walk(
        &self,
        scope: &mut Scope<'_>,
        limit: Option<u32>,
        backwards: bool,
        init: Code,
    ) -> Res<Traversal> {
        let start = self
            .start
            .as_ref()
            .ok_or("range iteration requires a start")?;
        if !start.ty.primitive() {
            return Err("an integer range requires primitive endpoints".into());
        }
        let mut body = vec![];
        let (test, size, item) = if let Some(end) = &self.end {
            let test = self.nonempty(scope)?;
            let size = Size::range(start, end, self.closed);
            let (at, other) = if backwards {
                (end, start)
            } else {
                (start, end)
            };
            let step = at.change(if backwards { "-" } else { "+" });
            if let Some(done) = &self.exhausted {
                let item = scope.save(at.get(), &mut body);
                let last = predicate("==", item.clone(), other.get());
                body.extend(done.set(last));
                body.extend(done.get().code);
                body.push(Step::If(
                    Expr::void().code,
                    pattern::append(step, Expr::void()).code,
                ));
                body.push(Step::Drop);
                (test, Size::Exhaustible(Box::new(size), done.get()), item)
            } else if backwards {
                body.extend(step);
                (test, size, at.get())
            } else {
                let item = scope.save(at.get(), &mut body);
                body.extend(step);
                (test, size, item)
            }
        } else {
            if backwards {
                return Err("cannot reverse an open-ended range".into());
            }
            let item = scope.save(start.get(), &mut body);
            body.extend(start.change("+"));
            (flag(true), Size::Infinite, item)
        };
        Ok(Traversal {
            init,
            test,
            body,
            advance: vec![],
            depth: 0,
            size: Some(size),
            place: None,
            limit: limit.or(self.limit),
            item: Some(item),
        })
    }

    fn query(&self, scope: &mut Scope<'_>, m: &MethodCall, code: &mut Code) -> Res<Expr> {
        let name = m.method.to_string();
        if m.turbofish.is_some() {
            return Err("infer the type from the range endpoints".into());
        }
        count(&name, m.args.len(), usize::from(name == "contains"))?;
        if name == "is_empty" {
            return Ok(select(self.nonempty(scope)?, flag(false), flag(true)));
        }
        if name == "contains" {
            let needle = &m.args[0];
            if scope.reference_depth(needle) == 0 {
                return Err("range contains expects a shared reference".into());
            }
            let hint = self.start.as_ref().or(self.end.as_ref()).map(|v| &v.ty);
            let v = scope.expr(needle, hint)?;
            let x = scope.save(v, code);
            let mut inside = flag(true);
            if let Some(a) = &self.start {
                inside = scope.range_compare("<=", a.get(), x.clone())?;
            }
            if let Some(b) = &self.end {
                let test = scope.range_compare(if self.closed { "<=" } else { "<" }, x, b.get())?;
                inside = scope.arithmetic("&&", inside, test)?;
            }
            return Ok(self.live(inside));
        }
        if let (Some(a), Some(b), true) = (&self.start, &self.end, self.closed) {
            return Ok(match name.as_str() {
                "start" => a.get(),
                "end" => b.get(),
                _ => Expr::call(
                    Op::Pack(vec![]),
                    vec![a.get(), b.get()],
                    Ty::Tuple(vec![a.ty.clone(), b.ty.clone()]),
                ),
            });
        }
        Err(format!("{name} needs a RangeInclusive"))
    }
}

pub(super) fn endpoints(scope: &mut Scope<'_>, start: &E, end: &E) -> Res<(Expr, Expr)> {
    let (first, last) = if expr::bare(start) && !expr::bare(end) {
        let last = scope.expr(end, None)?;
        (scope.expr(start, Some(&last.ty))?, last)
    } else {
        let hint = (expr::bare(start) && expr::bare(end)).then(|| {
            if signed_literal(start).is_some_and(|n| n < 0)
                || signed_literal(end).is_some_and(|n| n < 0)
            {
                Ty::I32
            } else {
                Ty::U32
            }
        });
        let first = scope.expr(start, hint.as_ref())?;
        let last = scope.expr(end, Some(&first.ty))?;
        (first, last)
    };
    Ok((first, last))
}

impl Scope<'_> {
    // RangeInclusive changes its end bound from Included to Excluded
    // when exhausted. The checked addition must run on the live arm only.
    pub(in crate::soroban::frontend) fn slice_span(
        &mut self,
        e: &E,
        recv: &Expr,
        code: &mut Code,
    ) -> Res<(Expr, Expr)> {
        let input = Input::read(self, e).ok_or("slice expects a range or a pair of Bound<u32>")?;
        let span = input.capture(self, None, Access::Take, code)?;
        for v in span.start.iter().chain(&span.end) {
            if span.pointer || v.ty != Ty::U32 {
                self.inference.constrain(&v.get(), &Ty::U32);
                return Err("SDK slice bounds must be u32".into());
            }
        }
        let lo = span.start.as_ref().map_or_else(|| number(0), Local::get);
        let hi = match &span.end {
            None => self.method(recv.clone(), "len", vec![], None)?,
            Some(end) if !span.closed => end.get(),
            Some(end) => {
                let next = self.arithmetic("+", end.get(), number(1))?;
                match &span.exhausted {
                    Some(done) => select(done.get(), end.get(), next),
                    None => next,
                }
            }
        };
        Ok((lo, hi))
    }

    // A custom GenRange gets the range itself, prior to any endpoint
    // adjustments by a delegated u64 draw.
    pub(in crate::soroban::frontend) fn prng_span(
        &mut self,
        e: &E,
        item: &Ty,
        code: &mut Code,
    ) -> Res<prng::Bounds> {
        let input = Input::read(self, e).ok_or("GenRange expects a range or two bounds")?;
        let span = input.capture(self, Some(item), Access::Take, code)?;
        if span.pointer || span.start.iter().chain(&span.end).any(|v| v.ty != *item) {
            return Err(format!("GenRange expects {item:?} endpoints"));
        }
        Ok(prng::Bounds::new(
            item.clone(),
            span.start.as_ref().map(|lo| (lo.get(), true)),
            span.end.as_ref().map(|hi| (hi.get(), span.closed)),
            span.exhausted.as_ref().map(Local::get),
        ))
    }

    // RangeBounds consumes the range with its *current* endpoints. For
    // RangeInclusive, Rust exposes an excluded end after exhaustion.
    pub(in crate::soroban::frontend) fn draw_bounds(
        &mut self,
        e: &E,
        code: &mut Code,
    ) -> Res<(Expr, Expr)> {
        let input = Input::read(self, e).ok_or("gen_range expects a u64 range")?;
        let span = input.capture(self, Some(&Ty::U64), Access::Take, code)?;
        if span.start.iter().chain(&span.end).any(|v| v.ty != Ty::U64) {
            return Err("gen_range expects u64 endpoints".into());
        }
        let lo = span
            .start
            .as_ref()
            .map_or_else(|| Expr::literal(Ty::U64, 0), Local::get);
        let mut hi = span
            .end
            .as_ref()
            .map_or_else(|| Expr::literal(Ty::U64, u64::MAX), Local::get);
        if let Some(done) = &span.exhausted {
            let excluded = self.arithmetic("-", hi.clone(), Expr::literal(Ty::U64, 1))?;
            hi = select(done.get(), excluded, hi);
        } else if span.end.is_some() && !span.closed {
            hi = self.arithmetic("-", hi, Expr::literal(Ty::U64, 1))?;
        }
        Ok((lo, hi))
    }

    pub(in crate::soroban::frontend) fn range_endpoint(&self, base: &E) -> bool {
        Input::read(self, base).is_some()
    }
    pub(in crate::soroban::frontend) fn range_query(
        &mut self,
        m: &MethodCall,
    ) -> Res<Option<Expr>> {
        if !matches!(
            m.method.to_string().as_str(),
            "is_empty" | "contains" | "start" | "end" | "into_inner"
        ) {
            return Ok(None);
        }
        let mut code = vec![];
        let base = &m.receiver;
        let Some(input) = Input::read(self, base) else {
            return Ok(None);
        };
        let span = input.capture(self, None, Access::Read, &mut code)?;
        let value = span.query(self, m, &mut code)?;
        if m.method == "into_inner" {
            span.access(Access::Take)?;
        }
        Ok(Some(pattern::append(code, value)))
    }
    pub(in crate::soroban::frontend) fn range_field(
        &mut self,
        field: &syn::ExprField,
    ) -> Res<Option<Expr>> {
        let Some(input) = Input::read(self, &field.base) else {
            return Ok(None);
        };
        let mut code = vec![];
        let s = input.capture(self, None, Access::Read, &mut code)?;
        if s.exhausted.is_some() {
            return Err("read a closed range with start() or end()".into());
        }
        let endpoint = match &field.member {
            syn::Member::Named(n) if n == "start" => &s.start,
            syn::Member::Named(n) if n == "end" => &s.end,
            _ => return Err("unknown range field".into()),
        };
        let value = endpoint
            .as_ref()
            .ok_or("this range omits that endpoint")?
            .get();
        Ok(Some(pattern::append(code, value)))
    }
}
