//! Relative positions in Rust scratch storage. No address is a Soroban
//! value. A pointer records an allocation and an offset, never a guest
//! address. Only observations independent of the actual base are allowed.
mod raw_parts;
mod strings;
use super::*;
use borrows::strip;
use heap::ownership::Generation;
use sdk::Handle;
use slices::{calc, checked, compare, num, require};

#[derive(Clone)]
pub(super) struct Origin {
    slot: u32,
    generation: Option<Generation>,
    index: Expr,
}
impl Origin {
    fn plus(self, by: Expr) -> Self {
        Self {
            slot: self.slot,
            generation: self.generation,
            index: calc("+", self.index, by),
        }
    }
}

struct Span {
    origin: Origin,
    ty: Ty,
    len: Expr,
}

#[derive(Clone)]
pub(super) struct Pointer {
    root: u32,
    generation: Option<Generation>,
    start: Expr,
    span: Option<Expr>,
    stride: u32,
    pointee: Ty,
    mutable: bool,
    wrapped: bool,
}

pub(super) fn stride(ty: &Ty) -> Res<u32> {
    match ty {
        Ty::Void => Ok(0),
        Ty::Bool => Ok(1),
        Ty::Char => Ok(4),
        Ty::Array(t, n) => stride(t)?
            .checked_mul(*n)
            .ok_or("element size overflow".into()),
        _ if ty.primitive() => Ok(ty.integer().unwrap().0 / 8),
        _ => Err("relative pointers require a primitive element or an array of primitives".into()),
    }
}

fn same_generation(a: Option<Generation>, b: Option<Generation>) -> Res<()> {
    if a != b {
        return Err("an allocation can move between these relative pointer observations".into());
    }
    Ok(())
}

fn flag(value: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(value))
}

fn relative(op: &str, x: Expr, y: Expr) -> Expr {
    Expr::call(
        Op::Arithmetic(format!("wrapping_{op}")),
        vec![x, y],
        Ty::U32,
    )
}

fn reference(e: &E) -> &E {
    match strip(e) {
        E::Reference(r) => strip(&r.expr),
        v => v,
    }
}

impl Scope<'_> {
    fn origin(&self, slot: u32) -> Origin {
        if let Some(stored) = self.positions.get(&slot) {
            return stored.clone();
        }
        if let Some(place) = self.aliases.get(&slot) {
            if let Some(start) = place.position() {
                let root = self.origin(place.slot);
                // make_contiguous may leave an already contiguous ring at
                // a nonzero physical head. Paired views are recorded above.
                if matches!(self.locals[slot as usize], Ty::Slice(..))
                    && matches!(self.locals[place.slot as usize], Ty::HeapDeque(_))
                {
                    let head = self.deque_head(place.slot).expect("bound contiguous view");
                    return root.plus(self.get(head)).plus(start);
                }
                return root.plus(start);
            }
        }
        Origin {
            slot,
            generation: self.allocation_generation(slot),
            index: num(0),
        }
    }

    pub(super) fn remember_position(&mut self, dst: u32, owner: u32) {
        self.positions.insert(dst, self.origin(owner));
    }

    // In Rust 1.96 an empty deque yields (0..0, 0..0). Otherwise the
    // first slice starts at head, the second at zero, even when empty.
    // Logical writeback offsets must never become physical addresses.
    pub(super) fn remember_deque_windows(&mut self, slot: u32, pattern: &syn::PatTuple) -> Res<()> {
        let root = self.origin(slot);
        let head = self.get(self.deque_head(slot)?);
        let empty = compare("==", arrays::len(&self.get(slot)), num(0));
        let start = expr::select(empty, num(0), head);
        for (pat, offset) in pattern.elems.iter().zip([start, num(0)]) {
            if let syn::Pat::Ident(id) = pat {
                if let Some(&(dst, _)) = self.names.get(&id.ident.to_string()) {
                    self.positions.insert(dst, root.clone().plus(offset));
                }
            }
        }
        Ok(())
    }

    // Preserve the already evaluated index for a later element_offset.
    // Re-reading the source expression here would duplicate side effects.
    pub(super) fn bind_position(&mut self, local: &syn::Local, code: &mut Code) -> Res<bool> {
        let Some(init) = &local.init else {
            return Ok(false);
        };
        if init.diverge.is_some() {
            return Ok(false);
        }
        let (pat, annotation) = match &local.pat {
            syn::Pat::Type(p) => (&*p.pat, Some(&*p.ty)),
            p => (p, None),
        };
        let syn::Pat::Ident(id) = pat else {
            return Ok(false);
        };
        if id.mutability.is_some() || id.by_ref.is_some() || id.subpat.is_some() {
            return Ok(false);
        }
        let init = strip(&init.expr);
        if self.bind_text_position(init, pat, annotation, code)? {
            return Ok(true);
        }
        let (parent, at) = match init {
            E::Reference(r) if r.mutability.is_none() => match strip(&r.expr) {
                E::Index(ix) => (&*ix.expr, Some(&*ix.index)),
                other => (other, None),
            },
            E::MethodCall(m)
                if m.method == "as_slice" && m.args.is_empty() && m.turbofish.is_none() =>
            {
                (&*m.receiver, None)
            }
            _ => return Ok(false),
        };
        let Some(&(slot, _)) = path(strip(parent))
            .ok()
            .as_ref()
            .and_then(|id| self.names.get(id))
        else {
            return Ok(false);
        };
        let base = self.get(slot);
        let queue = matches!(base.ty, Ty::HeapDeque(_));
        if !(matches!(base.ty, Ty::Array(..) | Ty::Slice(..) | Ty::HeapVec(_))
            || queue && at.is_none())
        {
            return Ok(false);
        }
        self.available(slot)?;
        let mut origin = self.origin(slot);
        let input = match at {
            Some(E::Range(r)) => {
                let bounds = self.slice_range(r, &base, code)?;
                origin = origin.plus(self.get(bounds.start));
                bounds.read(base, false, code)
            }
            Some(index) => {
                let pos = self.expr(index, Some(&Ty::U32))?;
                let pos = self.save(pos, code);
                arrays::guard(code, &pos, &base);
                origin = origin.plus(pos.clone());
                arrays::item(base, pos)
            }
            None => self.expr(init, None)?,
        };
        let input = match annotation {
            None => input,
            Some(syn::Type::Reference(r)) if r.mutability.is_none() => match &*r.elem {
                syn::Type::Slice(s) => {
                    let t = self.local_type(&s.elem)?;
                    let Some((element, n)) = input.ty.sequence() else {
                        return Err("expected an array or slice initializer".into());
                    };
                    if *element != t {
                        return Err("slice element type does not match its initializer".into());
                    }
                    input.array_view(Ty::Slice(Box::new(t), n))
                }
                other => input.expect(&self.local_type(other)?)?,
            },
            _ => return Err("bind a shared reference directly to its value".into()),
        };
        let dst = self.locals.len() as u32;
        self.positions.insert(dst, origin);
        let vector = matches!(input.ty, Ty::HeapVec(_) | Ty::HeapDeque(_));
        self.bind_shared(pat, input, 1, code)?;
        if vector {
            self.snapshot_capacity(slot, dst, code);
        }
        Ok(true)
    }

    fn span(&mut self, e: &E, mutable: bool, code: &mut Code) -> Res<Span> {
        let e = strip(e);
        if let E::Reference(r) = e {
            if mutable && r.mutability.is_none() {
                return Err("a mutable pointer needs exclusive access".into());
            }
            return self.span(&r.expr, mutable, code);
        }
        if let Some(text) = self.text_span(e, mutable, code)? {
            return Ok(text);
        }
        if let E::MethodCall(m) = e {
            if m.args.is_empty()
                && m.turbofish.is_none()
                && (m.method == "as_mut_slice" || (m.method == "as_slice" && !mutable))
            {
                return self.span(&m.receiver, mutable || m.method == "as_mut_slice", code);
            }
        }
        if let E::Index(ix) = e {
            if let E::Range(r) = strip(&ix.index) {
                let slot = self.location_slot(&ix.expr, mutable)?;
                let base = self.get(slot);
                let (t, _) = base
                    .ty
                    .sequence()
                    .ok_or("take a pointer to a local slice")?;
                let bounds = self.slice_range(r, &base, code)?;
                require(code, bounds.valid);
                let lo = self.get(bounds.start);
                return Ok(Span {
                    origin: self.origin(slot).plus(lo.clone()),
                    ty: t.clone(),
                    len: calc("-", self.get(bounds.end), lo),
                });
            }
        }
        if let Some(s) = self.scratch(e) {
            self.available(s.slot)?;
            if mutable && !s.mutable {
                return Err("a mutable scratch pointer needs let mut".into());
            }
            let ty = &self.locals[s.slot as usize];
            if ty == &Ty::Void {
                return Err(
                    "specify the type of uninitialized scratch before taking a pointer".into(),
                );
            }
            return Ok(Span {
                origin: self.origin(s.slot),
                ty: match (ty, s.count) {
                    (Ty::Slice(t, _), Some(_)) => (**t).clone(),
                    _ => ty.clone(),
                },
                len: num(s.count.unwrap_or(1)),
            });
        }
        let slot = self.location_slot(e, mutable)?;
        let base = self.get(slot);
        let (t, _) = base
            .ty
            .sequence()
            .ok_or("take a pointer to a named array or slice")?;
        Ok(Span {
            origin: self.origin(slot),
            ty: t.clone(),
            len: arrays::len(&base),
        })
    }

    fn location_slot(&self, e: &E, mutable: bool) -> Res<u32> {
        let slot = if mutable {
            self.writable(e)?
        } else {
            let name = path(strip(e))?;
            let &(slot, _) = self
                .names
                .get(&name)
                .ok_or("use a named local for pointer observations")?;
            self.available(slot)?;
            slot
        };
        if matches!(self.locals[slot as usize], Ty::HeapDeque(_)) {
            return Err("take a relative pointer to one of the deque's two slices".into());
        }
        if mutable && self.references.contains_key(&slot) && !self.aliases.contains_key(&slot) {
            return Err("a mutable pointer needs exclusive access".into());
        }
        Ok(slot)
    }

    fn element_offset(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        count("element_offset", m.args.len(), 1)?;
        let mut code = vec![];
        let v = self.span(&m.receiver, false, &mut code)?;
        let (other, t) = match reference(&m.args[0]) {
            E::Index(ix) => {
                let input = self.span(&ix.expr, false, &mut code)?;
                let i = self.expr(&ix.index, Some(&Ty::U32))?;
                let i = self.save(i, &mut code);
                require(&mut code, compare("<", i.clone(), input.len));
                (input.origin.plus(i), input.ty)
            }
            e => {
                let slot = self.location_slot(e, false)?;
                (self.origin(slot), self.locals[slot as usize].clone())
            }
        };
        if t != v.ty {
            return Err("element_offset requires a reference to the same element type".into());
        }
        if stride(&t)? == 0 {
            require(&mut code, flag(false))
        }
        let value = if other.slot == v.origin.slot {
            same_generation(other.generation, v.origin.generation)?;
            let offset = relative("sub", other.index, v.origin.index);
            checked(compare("<", offset.clone(), v.len), offset)
        } else {
            for root in [other.slot, v.origin.slot] {
                if self.references.contains_key(&root)
                    || matches!(self.locals[root as usize], Ty::Slice(..))
                {
                    return Err("cannot establish whether these views share an allocation".into());
                }
            }
            outcomes::absent(None, &Ty::Option(Box::new(Ty::U32)))
        };
        Ok(pattern::append(code, value))
    }

    fn relative_pointer(&mut self, e: &E, code: &mut Code) -> Res<Option<Pointer>> {
        let e = strip(e);
        match e {
            E::Call(c) => {
                if let Some(v) = self.raw_box(c)? {
                    let size = stride(&v.ty)?;
                    let pointee = v.ty.clone();
                    let root = self.save_position(v, code);
                    return Ok(Some(Pointer {
                        root,
                        generation: None,
                        start: num(0),
                        span: None,
                        stride: size,
                        pointee,
                        mutable: true,
                        wrapped: false,
                    }));
                }
            }
            E::Path(_) => {
                if let Some(Handle::Pointer(ptr)) = self.handles.get(&path(e).unwrap_or_default()) {
                    return Ok(Some((**ptr).clone()));
                }
            }
            E::Field(f) => {
                let syn::Member::Named(field) = &f.member else {
                    return Ok(None);
                };
                if field != "start" && field != "end" {
                    return Ok(None);
                }
                let Some(mut p) = self.relative_pointer(&f.base, code)? else {
                    return Ok(None);
                };
                let size = p
                    .span
                    .take()
                    .ok_or("start and end require a pointer range")?;
                if field == "end" {
                    p.start = calc("+", p.start, size)
                }
                return Ok(Some(p));
            }
            E::MethodCall(m) if m.turbofish.is_none() => {
                let op = m.method.to_string();
                match op.as_str() {
                    "as_ptr" | "as_mut_ptr" | "as_ptr_range" | "as_mut_ptr_range" => {
                        count(&op, m.args.len(), 0)?;
                        let v = self.span(&m.receiver, op.contains("_mut"), code)?;
                        let stride = stride(&v.ty)?;
                        let offset = |i| calc("*", i, num(stride));
                        let range = op.ends_with("_range");
                        return Ok(Some(Pointer {
                            root: v.origin.slot,
                            generation: v.origin.generation,
                            start: offset(v.origin.index),
                            stride,
                            pointee: v.ty,
                            mutable: op.contains("_mut"),
                            wrapped: false,
                            span: range.then(|| offset(v.len)),
                        }));
                    }
                    "wrapping_add" | "wrapping_sub" | "cast_const" | "cast_mut" => {
                        let Some(mut p) = self.relative_pointer(&m.receiver, code)? else {
                            return Ok(None);
                        };
                        if p.span.is_some() {
                            return Err("select start or end before moving a pointer".into());
                        }
                        let cast = op.starts_with("cast");
                        count(&op, m.args.len(), usize::from(!cast))?;
                        if cast {
                            p.mutable = op == "cast_mut";
                        } else {
                            let arg = self.expr(&m.args[0], Some(&Ty::U32))?;
                            let arg = self.save(arg, code);
                            let step = relative("mul", arg, num(p.stride));
                            p.start = relative(
                                if op == "wrapping_add" { "add" } else { "sub" },
                                p.start,
                                step,
                            );
                            p.wrapped = true;
                        }
                        return Ok(Some(p));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(None)
    }
    pub(super) fn bind_pointer(&mut self, local: &syn::Local, code: &mut Code) -> Res<bool> {
        let Some(init) = &local.init else {
            return Ok(false);
        };
        if let E::MethodCall(m) = strip(&init.expr) {
            if m.method == "into_raw_parts" {
                return self.bind_raw_parts(local, m, code);
            }
        }
        let Some(mut p) = self.relative_pointer(&init.expr, code)? else {
            return Ok(false);
        };
        let pat = match &local.pat {
            syn::Pat::Type(t) => {
                let syn::Type::Ptr(pt) = &*t.ty else {
                    return Err("use a raw pointer type for a relative pointer".into());
                };
                if p.span.is_some() || self.local_type(&pt.elem)? != p.pointee {
                    return Err("relative pointer pointee does not match its initializer".into());
                }
                if pt.mutability.is_some() && !p.mutable {
                    return Err("a mutable pointer needs exclusive access".into());
                }
                p.mutable = pt.mutability.is_some();
                &*t.pat
            }
            p => p,
        };
        let syn::Pat::Ident(id) = pat else {
            return Err("bind a relative pointer to a name".into());
        };
        if id.mutability.is_some()
            || id.by_ref.is_some()
            || id.subpat.is_some()
            || init.diverge.is_some()
        {
            return Err("use an immutable name for a relative pointer".into());
        }
        // Capture endpoints before the caller changes a slice binding.
        p.start = self.save(p.start, code);
        p.span = p.span.map(|v| self.save(v, code));
        self.bind_pointer_name(&id.ident, p)?;
        Ok(true)
    }

    fn bind_pointer_name(&mut self, id: &syn::Ident, p: Pointer) -> Res<()> {
        let name = id.to_string();
        if self.env == Some(&name)
            || name == "result"
            || self.defs.storage.contains_key(&name)
            || self.handles.contains_key(&name)
        {
            return Err("use a fresh pointer name".into());
        }
        self.names.remove(&name);
        self.handles
            .insert(name, Handle::Pointer(std::rc::Rc::new(p)));
        Ok(())
    }

    pub(super) fn pointer_method(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Expr>> {
        if m.turbofish.is_some() {
            return Ok(None);
        }
        let op = m.method.to_string();
        if op == "element_offset" {
            return self.element_offset(m).map(Some);
        }
        if !matches!(op.as_str(), "is_null" | "is_empty" | "contains") {
            return Ok(None);
        }
        let mut code = vec![];
        let Some(p) = self.relative_pointer(&m.receiver, &mut code)? else {
            return Ok(None);
        };
        count(&op, m.args.len(), usize::from(op == "contains"))?;
        let value = match (op.as_str(), p.span) {
            ("is_null", None) if !p.wrapped => flag(false),
            ("is_empty", Some(len)) => compare("==", len, num(0)),
            ("contains", Some(len)) => {
                let other = self
                    .relative_pointer(reference(&m.args[0]), &mut code)?
                    .ok_or("expected a relative pointer")?;
                if other.span.is_some() || p.root != other.root || p.stride != other.stride {
                    return Err(
                        "compare pointers from the same allocation and element layout".into(),
                    );
                }
                same_generation(p.generation, other.generation)?;
                compare("<", relative("sub", other.start, p.start), len)
            }
            _ => return Err("this pointer observation depends on an absolute address".into()),
        };
        Ok(Some(pattern::append(code, value)))
    }

    pub(super) fn pointer_comparison(
        &mut self,
        e: &syn::ExprBinary,
        op: &str,
    ) -> Res<Option<Expr>> {
        if !matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=") {
            return Ok(None);
        }
        let mut code = vec![];
        let Some(x) = self.relative_pointer(&e.left, &mut code)? else {
            return Ok(None);
        };
        let y = self
            .relative_pointer(&e.right, &mut code)?
            .ok_or("compare a relative pointer with a pointer")?;
        if x.root != y.root || x.stride != y.stride || x.span.is_some() || y.span.is_some() {
            return Err("compare pointers from the same allocation and element layout".into());
        }
        same_generation(x.generation, y.generation)?;
        if (x.wrapped || y.wrapped) && !matches!(op, "==" | "!=") {
            return Err("ordering moved pointers depends on an absolute address".into());
        }
        Ok(Some(pattern::append(code, compare(op, x.start, y.start))))
    }
}
