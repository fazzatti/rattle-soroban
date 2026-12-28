//! Bound<&T> views on the concrete endpoints captured for a GenRange
//! implementation. Neither inspecting a bound nor cloning its integer
//! consumes the range or changes the stream.
use super::*;

#[derive(Clone)]
pub(super) struct Edge {
    value: Expr,
    inclusive: bool,
    exhausted: Option<Expr>,
}

impl Edge {
    pub(super) fn new(value: Expr, inclusive: bool, exhausted: Option<Expr>) -> Self {
        Self {
            value,
            inclusive,
            exhausted,
        }
    }

    // RangeInclusive changes its end to Excluded after exhaustion. Keep
    // this distinction when the caller forwards that end, even as a new
    // lower bound. An inactive adjustment must never execute or trap.
    pub(super) fn select(&self, evaluate: impl Fn(Expr, bool) -> Expr) -> Expr {
        let value = evaluate(self.value.clone(), self.inclusive);
        match &self.exhausted {
            Some(done) => expr::select(done.clone(), evaluate(self.value.clone(), false), value),
            None => value,
        }
    }
}

#[derive(Clone)]
pub(in crate::soroban::frontend) struct Endpoint {
    source: Rc<Bounds>,
    end: bool,
    owned: bool,
}

impl Endpoint {
    fn edge(&self) -> Option<&Edge> {
        if self.end {
            self.source.end.as_ref()
        } else {
            self.source.start.as_ref()
        }
    }

    pub(in crate::soroban::frontend) fn borrowed(&self) -> bool {
        !self.owned
    }

    // These small tags are visible only to the local pattern matcher.
    pub(in crate::soroban::frontend) fn discriminant(&self) -> Expr {
        match self.edge() {
            None => Expr::literal(Ty::U32, 0),
            Some(edge) => {
                edge.select(|_, included| Expr::literal(Ty::U32, if included { 1 } else { 2 }))
            }
        }
    }

    pub(in crate::soroban::frontend) fn payload(&self) -> Expr {
        // Even a statically unbounded input must typecheck the other
        // arms. Their setup runs only on a matching discriminant.
        self.edge().map_or_else(
            || Expr::literal(self.source.item.clone(), 0),
            |e| e.value.clone(),
        )
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn prng_endpoint(&self, expr: &E) -> Res<Option<Endpoint>> {
        let endpoint = match borrows::strip(expr) {
            E::Path(p) if p.path.segments.len() == 1 => {
                let Some(Handle::PrngBound(view)) =
                    self.handles.get(&p.path.segments[0].ident.to_string())
                else {
                    return Ok(None);
                };
                view.clone()
            }
            E::MethodCall(m) if m.method == "start_bound" || m.method == "end_bound" => {
                let Some(Handle::PrngRange(source)) = self.handle(&m.receiver) else {
                    return Ok(None);
                };
                if !m.args.is_empty() || m.turbofish.is_some() {
                    return Err("RangeBounds accessors take no arguments".into());
                }
                Endpoint {
                    source,
                    end: m.method == "end_bound",
                    owned: false,
                }
            }
            E::Call(c) => {
                let E::Path(p) = borrows::strip(&c.func) else {
                    return Ok(None);
                };
                let path = &p.path.segments;
                if p.qself.is_some()
                    || path.len() != 2
                    || path[0].ident != "RangeBounds"
                    || !matches!(
                        path[1].ident.to_string().as_str(),
                        "start_bound" | "end_bound"
                    )
                    || self.defs.names.local_traits.contains_key("RangeBounds")
                {
                    return Ok(None);
                }
                let Some(Handle::PrngRange(source)) =
                    c.args.first().and_then(|arg| self.handle(arg))
                else {
                    return Ok(None);
                };
                if c.args.len() != 1
                    || !events::operand(&c.args[0]).1
                    || path.iter().any(|p| !p.arguments.is_none())
                {
                    return Err(
                        "pass the GenRange argument by shared reference to RangeBounds".into(),
                    );
                }
                Endpoint {
                    source,
                    end: path[1].ident == "end_bound",
                    owned: false,
                }
            }
            E::MethodCall(m)
                if m.method == "cloned" || m.method == "copied" || m.method == "clone" =>
            {
                let Some(mut view) = self.prng_endpoint(&m.receiver)? else {
                    return Ok(None);
                };
                if !m.args.is_empty()
                    || m.turbofish.is_some()
                    || m.method == "copied"
                    || (m.method == "cloned" && view.owned)
                {
                    return Err("use .cloned() on Bound<&T> to get an owned endpoint".into());
                }
                view.owned |= m.method == "cloned";
                view
            }
            _ => return Ok(None),
        };
        if endpoint.borrowed() && endpoint.source.moved.get() {
            return Err("the GenRange argument has already been moved".into());
        }
        Ok(Some(endpoint))
    }

    // Bounds can be reassembled as either (Bound<&T>, Bound<&T>) or
    // (Bound<T>, Bound<T>). An explicit neighbor still has to match
    // both T and the borrow mode. Evaluate it at its original position.
    pub(in crate::soroban::frontend::prng) fn projected_pair(
        &mut self,
        pair: &syn::ExprTuple,
        item: &Ty,
        code: &mut Code,
    ) -> Res<Option<Bounds>> {
        if pair.elems.len() != 2
            || (self.prng_endpoint(&pair.elems[0])?.is_none()
                && self.prng_endpoint(&pair.elems[1])?.is_none())
        {
            return Ok(None);
        }
        let mut mode = None;
        let mut capture = |expr: &E| -> Res<Option<Edge>> {
            if let Some(endpoint) = self.prng_endpoint(expr)? {
                let depth = usize::from(endpoint.borrowed());
                if endpoint.source.item != *item
                    || mode.replace(depth).is_some_and(|prev| prev != depth)
                {
                    return Err(
                        "expected two GenRange bounds with matching endpoint and borrow types"
                            .into(),
                    );
                }
                return Ok(endpoint.edge().cloned());
            }
            let Some((expr, inclusive)) = self.bound_value(expr, item, &mut mode)? else {
                return Ok(None);
            };
            let value = self.range_operand(events::operand(expr).0, item)?;
            Ok(Some(Edge::new(self.save(value, code), inclusive, None)))
        };
        let start = capture(&pair.elems[0])?;
        let end = capture(&pair.elems[1])?;
        Ok(Some(Bounds {
            item: item.clone(),
            start,
            end,
            moved: Cell::new(false),
        }))
    }
}
