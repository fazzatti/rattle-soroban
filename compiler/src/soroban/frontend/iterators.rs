//! Lower Rust and SDK iteration. A traversal evaluates its source and all
//! adapter arguments once. A single loop implements all lazy operations.
//! The same code is used for bounded unrolling and native Wasm loops.
mod adapters;
mod character;
pub(super) mod chunks;
mod collect;
mod cursor;
mod deque;
mod encoding;
pub(super) use cursor::Cursor;
mod fields;
mod fusion;
mod groups;
mod nested;
mod ordered;
mod ordering;
mod pull;
mod sdk_vec;
mod sets;
mod size;
mod spans;
pub(super) use spans::Span;
mod strings;
use size::Size;
use spans::Access;
mod tally;
mod terminal;
mod unwrapped;
use super::*;
use control::scoped;
use expr::{bounded, loop_bound, select};
use unwrapped::Adapter;

type MethodCall = syn::ExprMethodCall;

struct Pipeline<'a> {
    source: &'a E,
    fallible: bool,
    by_ref: Option<bool>,
    adapters: Vec<Adapter<'a>>,
}

fn strip_parens(mut e: &E) -> &E {
    while let E::Paren(p) = e {
        e = &p.expr;
    }
    e
}

impl<'a> Pipeline<'a> {
    fn parse(scope: &Scope<'_>, mut e: &'a E) -> Option<Self> {
        let mut adapters = vec![];
        loop {
            match strip_parens(e) {
                src if cursor::named(scope, src).is_some()
                    || scope.cloned_cursor(src).is_some()
                    || spans::Input::read(scope, src).is_some()
                    || matches!(src,E::Call(c) if character::decoder(c)) =>
                {
                    adapters.reverse();
                    return Some(Self {
                        source: strip_parens(e),
                        fallible: false,
                        by_ref: None,
                        adapters,
                    });
                }
                E::MethodCall(m)
                    if chunks::source(m)
                        || groups::source(m)
                        || fields::source(m)
                        || encoding::source(m)
                        || character::source(m)
                        || strings::source(m)
                        || scope.text_drain_source(m)
                        || deque::source(scope, m)
                        || ordered::projection(scope, m)
                        || sets::source(scope, m) =>
                {
                    adapters.reverse();
                    return Some(Self {
                        source: strip_parens(e),
                        fallible: false,
                        by_ref: None,
                        adapters,
                    });
                }
                E::Call(c) => {
                    if let Some((source, fallible)) = scope.qualified_iterator(c) {
                        adapters.reverse();
                        return Some(Self {
                            source,
                            fallible,
                            by_ref: (!fallible).then_some(false),
                            adapters,
                        });
                    }
                    let (adapter, input) = Adapter::qualified(scope, c)?;
                    adapters.push(adapter);
                    e = input;
                }
                E::MethodCall(m) => match m.method.to_string().as_str() {
                    "iter" | "iter_mut" | "into_iter" | "into_try_iter" | "try_iter"
                        if m.args.is_empty() && m.turbofish.is_none() =>
                    {
                        adapters.reverse();
                        return Some(Self {
                            source: strip_parens(&m.receiver),
                            by_ref: (m.method == "iter" || m.method == "iter_mut")
                                .then_some(m.method == "iter_mut"),
                            fallible: m.method == "try_iter" || m.method == "into_try_iter",
                            adapters,
                        });
                    }
                    "rev" | "unwrapped" | "copied" | "cloned" | "map" | "enumerate" | "filter"
                    | "filter_map" | "inspect" | "skip" | "take" | "skip_while" | "take_while"
                    | "map_while" | "step_by" | "zip" | "chain" | "scan" | "flat_map"
                    | "flatten" | "cycle" | "fuse" | "by_ref" | "peekable" => {
                        adapters.push(Adapter::method(m));
                        e = &m.receiver;
                    }
                    _ => return None,
                },
                _ => return None,
            }
        }
    }

    // A char maps to a small iterator, a str to a String. Resolve the
    // shared method once, including calls whose receiver has side effects.
    fn direct_case(&self, scope: &mut Scope<'_>) -> Res<Option<(&'a MethodCall, Expr)>> {
        if let E::MethodCall(m) = self.source {
            if self.adapters.is_empty()
                && self.by_ref.is_none()
                && (m.method == "to_lowercase" || m.method == "to_uppercase")
            {
                return Ok(Some((m, scope.expr(&m.receiver, None)?)));
            }
        }
        Ok(None)
    }

    fn start(
        self,
        scope: &mut Scope<'_>,
        limit: Option<u32>,
        reverse: bool,
        pat: Option<&syn::Pat>,
    ) -> Res<Traversal> {
        self.traverse(scope, limit, reverse, pat, Access::Take, None)
    }

    fn traverse(
        self,
        scope: &mut Scope<'_>,
        limit: Option<u32>,
        reverse: bool,
        pat: Option<&syn::Pat>,
        access: Access,
        capture: Option<&mut Option<cursor::Window>>,
    ) -> Res<Traversal> {
        let mut backwards = reverse;
        for adapter in self.adapters.iter().rev() {
            if adapter.method == "rev" {
                backwards = !backwards;
            } else if backwards
                && !matches!(
                    adapter.method.to_string().as_str(),
                    "copied"
                        | "cloned"
                        | "unwrapped"
                        | "map"
                        | "filter"
                        | "filter_map"
                        | "inspect"
                        | "chain"
                        | "flat_map"
                        | "flatten"
                        | "enumerate"
                        | "take"
                        | "skip"
                        | "step_by"
                        | "zip"
                        | "fuse"
                        | "by_ref"
                        | "peekable"
                )
            {
                return Err("put rev() directly after the collection iterator".into());
            }
        }
        let base = scope.locals.len() as u32;
        // Keep the direct bounded range for clauses and loop
        // invariants. Saved ranges and open prefixes need real state.
        let span = match self.source {
            E::Range(r) if r.end.is_some() || (pat.is_some() && limit.is_none()) => None,
            src => spans::Input::read(scope, src),
        };
        let cursor = cursor::named(scope, self.source);
        let copy = scope.cloned_cursor(self.source);
        let mut walk = match self.source {
            _ if span.is_some() => {
                let mut init = vec![];
                let access = match self.adapters.first() {
                    Some(m) if m.method == "by_ref" => Access::Advance,
                    Some(_) => Access::Take,
                    None => access,
                };
                span.unwrap()
                    .capture(scope, None, access, &mut init)?
                    .walk(scope, limit, backwards, init)?
            }
            _ if cursor.is_some() || copy.is_some() => {
                if self.by_ref.is_some()
                    || self.fallible
                    || self.adapters.iter().any(|m| m.method == "cycle")
                {
                    return Err("traverse a named iterator forwards or reverse the source before binding it".into());
                }
                if let Some(source) = copy {
                    let mut init = vec![];
                    let mut walk = source.duplicate(scope, &mut init)?.walk(limit, backwards)?;
                    walk.init = init;
                    walk
                } else {
                    let cursor = cursor.unwrap();
                    cursor.available(scope)?;
                    cursor.walk(limit, backwards)?
                }
            }
            E::Call(c) if character::decoder(c) => {
                Traversal::decode_units(scope, c, limit, backwards)?
            }
            E::MethodCall(m) if scope.text_drain_source(m) => {
                let text = owned_text::view(scope.drain_text(m)?);
                let mut chars = m.clone();
                chars.method = syn::parse_quote!(chars);
                chars.args.clear();
                Traversal::text(scope, &chars, text, limit, backwards)?
            }
            E::MethodCall(m) if character::source(m) || strings::source(m) => {
                let value = owned_text::view(scope.expr(&m.receiver, None)?);
                if strings::source(m)
                    || (matches!(value.ty, Ty::Text(_))
                        && m.method.to_string().starts_with("escape_"))
                {
                    Traversal::text(scope, m, value, limit, backwards)?
                } else {
                    Traversal::character(scope, m, value, limit, backwards, None)?
                }
            }
            E::MethodCall(m) if fields::source(m) => {
                let value = owned_text::view(scope.expr(&m.receiver, None)?);
                Traversal::fields(scope, m, limit, backwards, value, vec![])?
            }
            E::MethodCall(m) if encoding::source(m) => {
                Traversal::encoded(scope, m, limit, backwards)?
            }
            E::MethodCall(m) if deque::source(scope, m) => {
                Traversal::deque(scope, m, limit, backwards)?
            }
            E::MethodCall(m) if sets::source(scope, m) => {
                Traversal::merge_sets(scope, m, limit, backwards)?
            }
            E::MethodCall(m) if chunks::source(m) => Traversal::chunks(scope, m, limit, backwards)?,
            E::MethodCall(m) if groups::source(m) => Traversal::groups(scope, m, limit, backwards)?,
            E::Range(range) if !self.fallible => {
                Traversal::range(scope, range, limit, backwards, pat)?
            }
            _ => Traversal::collection(scope, &self, limit, backwards, pat, capture)?,
        };
        let mut exact = true;
        for adapter in &self.adapters {
            let m = adapter.checked(scope, &walk)?;
            if m.method == "rev" {
                backwards = !backwards;
            }
            if m.method == "zip" || m.method == "chain" {
                walk = walk.combine(scope, m, limit, backwards)?;
                exact = false;
            } else if matches!(m.method.to_string().as_str(), "flatten" | "flat_map") {
                walk = walk.flat(scope, m, limit, backwards)?;
                exact = false;
            } else if m.method == "cycle" {
                if m.turbofish.is_some() || !m.args.is_empty() || walk.place.is_some() {
                    return Err("cycle needs a clonable iterator and no arguments".into());
                }
                walk = walk.cycle(scope, base, limit)?;
                exact = true;
            } else {
                walk.adapt(scope, m, &mut exact, backwards)?;
            }
        }
        Ok(walk)
    }
}

pub(super) struct Local {
    index: u32,
    ty: Ty,
}

impl Local {
    pub(super) fn fresh(scope: &mut Scope<'_>, ty: Ty) -> Self {
        let index = scope.locals.len() as u32;
        scope.locals.push(ty.clone());
        Self { index, ty }
    }

    pub(super) fn new(scope: &mut Scope<'_>, init: Expr, code: &mut Code) -> Self {
        let slot = Self::fresh(scope, init.ty.clone());
        code.extend(slot.set(init));
        slot
    }

    pub(super) fn get(&self) -> Expr {
        Expr::one(self.ty.clone(), Step::Get(self.index))
    }

    pub(super) fn set(&self, expr: Expr) -> Code {
        debug_assert_eq!(self.ty, expr.ty);
        let mut code = expr.code;
        code.push(Step::Set(self.index));
        code
    }

    fn change(&self, op: &str) -> Code {
        self.set(binary(
            op,
            self.get(),
            Expr::literal(self.ty.clone(), 1),
            self.ty.clone(),
        ))
    }
}

fn number(n: u32) -> Expr {
    Expr::literal(Ty::U32, n)
}

fn binary(op: &str, x: Expr, y: Expr, ret: Ty) -> Expr {
    debug_assert_eq!(x.ty, y.ty);
    Expr::call(Op::Arithmetic(op.into()), vec![x, y], ret)
}

fn predicate(op: &str, x: Expr, y: Expr) -> Expr {
    slices::compare(op, x, y)
}

fn unless(test: Expr, skip: Code, level: u32) -> Code {
    exit_on(test, false, skip, level)
}

fn exit_on(test: Expr, when_true: bool, mut skip: Code, level: u32) -> Code {
    let keep = Expr::void().code;
    skip.extend_from_slice(&keep);
    skip.push(Step::Leave(level));
    let mut code = test.code;
    code.push(if when_true {
        Step::If(skip, keep)
    } else {
        Step::If(keep, skip)
    });
    code.push(Step::Drop);
    code
}

pub(super) struct Traversal {
    init: Code,
    test: Expr,
    body: Code,
    advance: Code,
    size: Option<Size>,
    limit: Option<u32>,
    // Direct range variables and fallible items may already be bound.
    item: Option<Expr>,
    place: Option<borrows::Place>,
    depth: usize,
}

impl Traversal {
    fn range(
        scope: &mut Scope<'_>,
        range: &syn::ExprRange,
        limit: Option<u32>,
        backwards: bool,
        pat: Option<&syn::Pat>,
    ) -> Res<Self> {
        let (Some(start), Some(end)) = (&range.start, &range.end) else {
            return Err("use a range with a start and end".into());
        };
        let inclusive = matches!(range.limits, syn::RangeLimits::Closed(_));
        let limit = limit.or_else(|| spans::limit(start, end, inclusive));
        let (first, last) = spans::endpoints(scope, start, end)?;
        Self::spans(scope, first, last, inclusive, limit, backwards, pat)
    }

    fn spans(
        scope: &mut Scope<'_>,
        first: Expr,
        last: Expr,
        inclusive: bool,
        limit: Option<u32>,
        backwards: bool,
        pat: Option<&syn::Pat>,
    ) -> Res<Self> {
        let last = last.expect(&first.ty)?;
        if !first.ty.primitive() {
            return Err("an integer range requires primitive endpoints".into());
        }
        let mut init = vec![];
        let start = Local::new(scope, first, &mut init);
        let end = Local::new(scope, last, &mut init);
        let test = predicate(if inclusive { "<=" } else { "<" }, start.get(), end.get());
        let (cursor, bound) = if backwards {
            (&end, &start)
        } else {
            (&start, &end)
        };
        let item = match pat {
            Some(syn::Pat::Ident(id))
                if id.mutability.is_none() && id.by_ref.is_none() && id.subpat.is_none() =>
            {
                // Bind the existing induction variable without an extra local.
                // This keeps the terminal vector proof's canonical loop shape.
                scope.name_slot(&id.ident.to_string(), cursor.index, false)?;
                None
            }
            _ => Some(cursor.get()),
        };
        let mut body = vec![];
        let mut advance = vec![];
        if backwards && !inclusive {
            body.extend(cursor.change("-"));
        } else {
            // Never increment MAX or decrement MIN after the last item.
            if inclusive {
                advance.extend(unless(
                    predicate("!=", cursor.get(), bound.get()),
                    vec![],
                    0,
                ));
            }
            advance.extend(cursor.change(if backwards { "-" } else { "+" }));
        }
        Ok(Self {
            init,
            test,
            body,
            advance,
            depth: 0,
            size: Some(Size::range(&start, &end, inclusive)),
            place: None,
            limit,
            item,
        })
    }

    fn collection(
        scope: &mut Scope<'_>,
        pipe: &Pipeline<'_>,
        limit: Option<u32>,
        backwards: bool,
        pat: Option<&syn::Pat>,
        capture: Option<&mut Option<cursor::Window>>,
    ) -> Res<Self> {
        let (source, fallible, by_ref) = (pipe.source, pipe.fallible, pipe.by_ref);
        let base = scope.locals.len() as u32;
        let mut init = vec![];
        let (source, by_ref) = match strip_parens(source) {
            E::Reference(r) if r.mutability.is_some() => (&*r.expr, Some(true)),
            other => match views::slice(other).or_else(|| views::elements(other)) {
                Some((_, false)) if by_ref == Some(true) => {
                    return Err("a shared slice cannot yield mutable items".into())
                }
                Some((root, mutable)) => (root, by_ref.or(Some(mutable))),
                None => (source, by_ref),
            },
        };
        let owner = if by_ref == Some(true) {
            Some(scope.writable(source)?)
        } else {
            None
        };
        let by_ref = by_ref.is_some();
        if let E::MethodCall(m) = source {
            if ordered::projection(scope, m) {
                if m.turbofish.is_some() || fallible || by_ref {
                    return Err("expected a direct ordered collection iterator".into());
                }
                let op = m.method.to_string();
                let range = matches!(op.as_str(), "range" | "range_mut");
                count(&op, m.args.len(), usize::from(range))?;
                let value = scope.expr(&m.receiver, None)?;
                if op.starts_with("into_") && !scope.spec {
                    let slot = scope.tree_slot(&m.receiver).expect("ordered projection");
                    scope.consume_allocation(slot)?;
                }
                let source = ordered::Source {
                    value,
                    projection: &op,
                    shared: !op.starts_with("into_"),
                    range: m.args.first(),
                    owner: (op == "values_mut" || op == "range_mut")
                        .then(|| scope.writable(&m.receiver))
                        .transpose()?,
                };
                return Self::ordered(scope, source, limit, backwards, pat);
            }
        }
        let v = scope.expr(source, None)?;
        if !scope.spec
            && !by_ref
            && scope.reference_depth(source) == 0
            && matches!(
                v.ty,
                Ty::HeapVec(_)
                    | Ty::HeapDeque(_)
                    | Ty::HeapList(_)
                    | Ty::BinaryHeap(_)
                    | Ty::HeapMap(..)
                    | Ty::HeapSet(_)
            )
        {
            if let Some(&(slot, _)) = path(borrows::strip(source))
                .ok()
                .as_ref()
                .and_then(|s| scope.names.get(s))
            {
                scope.consume_allocation(slot)?;
            }
        }
        if matches!(v.ty, Ty::HeapMap(..) | Ty::HeapSet(_)) && !fallible {
            let source = ordered::Source {
                value: v,
                projection: "",
                range: None,
                shared: by_ref || scope.reference_depth(source) > 0,
                owner,
            };
            return Self::ordered(scope, source, limit, backwards, pat);
        }
        if !fallible {
            if let Some((item, _)) = outcomes::parts(&v.ty) {
                let item = item.clone();
                let value = scope.save(v, &mut init);
                let more = Local::new(scope, outcomes::present(&value), &mut init);
                return Ok(Self {
                    init,
                    size: Some(Size::Exact(select(more.get(), number(1), number(0)))),
                    test: more.get(),
                    body: vec![],
                    advance: more.set(Expr::literal(Ty::Bool, 0)),
                    depth: usize::from(by_ref || scope.reference_depth(source) > 0),
                    limit: limit.or(Some(1)),
                    place: owner.map(borrows::Place::success),
                    item: Some(outcomes::get(&value, &item)),
                });
            }
        }
        let depth = usize::from(
            v.ty.sequence_storage().is_some() && (by_ref || scope.reference_depth(source) > 0),
        );
        let limit = limit.or_else(|| v.ty.sequence().map(|(_, n)| n).filter(|n| *n <= 64));
        if owner.is_some() && matches!(v.ty, Ty::BinaryHeap(_)) {
            return Err("BinaryHeap exposes shared iterators only".into());
        }
        if owner.is_some() && v.ty.sequence_storage().is_none() {
            return Err("iter_mut needs a local array, Option or Result".into());
        }
        let container = scope.save(v, &mut init);
        let index = Local::new(scope, number(0), &mut init);
        let mut body = vec![];
        let mut pos = index.get();
        let end_slot = scope.locals.len() as u32;
        scope.locals.push(Ty::U32);
        let end = Expr::one(Ty::U32, Step::Get(end_slot));
        if let Some(window) = capture.filter(|_| owner.is_none() && pipe.indexed(&container.ty)) {
            *window = Some(cursor::Window::new(base, index.index, end_slot, backwards));
        } else if backwards {
            let from_back = binary("-", end.clone(), index.get(), Ty::U32);
            pos = scope.save(binary("-", from_back, number(1), Ty::U32), &mut body);
        }
        let place = owner.map(|slot| borrows::Place::element(slot, pos.clone()));
        let item = if fallible {
            match pat {
                Some(pat) => {
                    scope.bind_try_item(pat, container.clone(), pos, &mut body)?;
                    None
                }
                None => Some(scope.try_item(container.clone(), pos, &mut body)?),
            }
        } else {
            Some(scope.iteration_item(container.clone(), pos, &mut body)?)
        };
        init.extend(scope.method(container, "len", vec![], Some(&Ty::U32))?.code);
        init.push(Step::Set(end_slot));
        let test = predicate("<", index.get(), end.clone());
        Ok(Self {
            init,
            test,
            body,
            advance: index.change("+"),
            size: Some(Size::Exact(end)),
            place,
            depth,
            limit,
            item,
        })
    }

    fn finish(mut self, tail: Code, result: Expr) -> Res<Expr> {
        self.body.extend(tail);
        let mut step = scoped(self.body);
        step.push(Step::Drop);
        step.extend(self.advance);
        step.extend(Expr::void().code);
        self.init
            .extend(scoped(bounded(self.test.code, step, self.limit)?));
        if result.ty != Ty::Void {
            self.init.push(Step::Drop);
            self.init.extend(result.code);
        }
        Ok(Expr {
            ty: result.ty,
            code: self.init,
        })
    }
}

fn signed_literal(e: &E) -> Option<i128> {
    match strip_parens(e) {
        E::Lit(syn::ExprLit {
            lit: syn::Lit::Int(n),
            ..
        }) => n.base10_parse().ok(),
        E::Unary(u) if matches!(u.op, syn::UnOp::Neg(_)) => signed_literal(&u.expr)?.checked_neg(),
        _ => None,
    }
}

impl Scope<'_> {
    pub(super) fn for_loop(&mut self, f: &syn::ExprForLoop) -> Res<Expr> {
        let loans = self.loaned.clone();
        let names = self.names.clone();
        let chain = Pipeline::parse(self, &f.expr).unwrap_or(Pipeline {
            source: &f.expr,
            fallible: false,
            by_ref: None,
            adapters: vec![],
        });
        let direct = chain.adapters.is_empty().then_some(&*f.pat);
        let walk = chain.start(self, loop_bound(&f.attrs)?, false, direct)?;
        let value = self.consume_for(f, walk)?;
        self.loaned = loans;
        self.names = names;
        Ok(value)
    }

    pub(super) fn consume_for(&mut self, f: &syn::ExprForLoop, mut walk: Traversal) -> Res<Expr> {
        let names = self.names.clone();
        let loans = self.loaned.clone();
        if let Some(item) = walk.item.take() {
            if let (Some(place), syn::Pat::Ident(id)) = (walk.place.take(), f.pat.as_ref()) {
                self.bind_borrow(&id.ident, place, item, &mut walk.body)?;
            } else {
                self.bind_shared(&f.pat, item, walk.depth, &mut walk.body)?;
            }
        }
        let (body, _) = self.loop_body(f.label.as_ref(), &f.body, Some(&Ty::Void))?;
        self.loaned = loans;
        self.names = names;
        walk.finish(body, Expr::void())
    }
}

impl Scope<'_> {
    pub(super) fn extend_heap(
        &mut self,
        slot: u32,
        source: &E,
        limit: Option<u32>,
        allow_shared: bool,
    ) -> Res<Expr> {
        let pipe = Pipeline::parse(self, source).unwrap_or(Pipeline {
            source,
            fallible: false,
            by_ref: None,
            adapters: vec![],
        });
        self.loaned.insert(slot);
        let mut walk = pipe.start(self, limit, false, None)?;
        self.loaned.remove(&slot);
        let item = walk.item.take().unwrap();
        let base = self.get(slot);
        let ty = match base.ty {
            Ty::HeapDeque(_) => Ty::HeapDeque(Box::new(item.ty.clone())),
            Ty::HeapList(_) => Ty::HeapList(Box::new(item.ty.clone())),
            Ty::BinaryHeap(_) => Ty::BinaryHeap(Box::new(item.ty.clone())),
            _ => heap::ty(&item.ty),
        };
        self.inference.constrain(&base, &ty);
        let target = base.expect(&ty)?;
        if !allow_shared && (walk.depth != 0 || self.pair_depths(&item).is_some()) {
            return Err("splice requires owned items. Use copied() or cloned()".into());
        }
        if walk.place.is_some() || walk.depth > 1 {
            return Err("extend requires owned or shared items".into());
        }
        let mut tail = vec![];
        slices::assign(&mut tail, slot, heap::pushed(target, item));
        tail.extend(Expr::void().code);
        walk.finish(tail, Expr::void())
    }
}
