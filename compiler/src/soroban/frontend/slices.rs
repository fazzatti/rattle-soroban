//! Borrowed array ranges. Bounds are captured before the first access.
//! A replacement has exactly the same length as the selected range, so
//! neither a sibling index nor the backing array's type can change.
mod allocated;
mod ascii;
pub(super) mod detach;
pub(super) mod disjoint;
pub(super) mod ordering;
pub(super) mod pieces;
pub(super) mod rows;
use super::*;
use arrays::{item, len};
use calls::host_expr;
use expr::select;

pub(super) fn num(n: u32) -> Expr {
    Expr::literal(Ty::U32, n)
}
fn flag(b: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(b))
}
fn index(slot: u32) -> Expr {
    Expr::one(Ty::U32, Step::Get(slot))
}

pub(super) fn compare(op: &str, left: Expr, right: Expr) -> Expr {
    if let Ty::NonZero(t) | Ty::Wrapping(t) | Ty::Saturating(t) = &left.ty {
        debug_assert_eq!(left.ty, right.ty);
        let word = *t.clone();
        return compare(op, left.array_view(word.clone()), right.array_view(word));
    }
    Expr::call(Op::Arithmetic(op.into()), vec![left, right], Ty::Bool)
}

pub(super) fn calc(op: &str, left: Expr, right: Expr) -> Expr {
    Expr::call(Op::Arithmetic(op.into()), vec![left, right], Ty::U32)
}

pub(super) fn require(code: &mut Code, test: Expr) {
    code.extend(Expr::call(Op::Assert, vec![test], Ty::Void).code);
    code.push(Step::Drop);
}

pub(super) fn checked(valid: Expr, value: Expr) -> Expr {
    let target = value.ty.clone().optional();
    select(
        valid,
        outcomes::wrap(value, &target),
        outcomes::absent(None, &target),
    )
}

pub(super) fn edge_index(base: &Expr, back: bool) -> Expr {
    if !back {
        return num(0);
    }
    if let Some((_, n)) = base.ty.array() {
        return num(n.saturating_sub(1));
    }
    let n = len(base);
    select(
        compare("==", n.clone(), num(0)),
        num(0),
        calc("-", n, num(1)),
    )
}

pub(super) fn contains(base: &Expr, target: Expr, n: u32) -> Expr {
    let mut found = flag(false);
    for i in (0..n).rev() {
        let eq = compare("==", item(base.clone(), num(i)), target.clone());
        let check = select(eq, flag(true), found);
        found = if base.ty.array().is_some() {
            check
        } else {
            select(compare("<", num(i), len(base)), check, flag(false))
        };
    }
    found
}

pub(super) fn storage(base: &Expr) -> (&'static str, Ty) {
    let (t, _) = base.ty.sequence_storage().unwrap();
    if *t == Ty::U8 {
        ("bytes", Ty::Bytes)
    } else {
        ("vec", Ty::Vec(Box::new(t.clone())))
    }
}

pub(super) fn raw(base: &Expr, lo: Expr, hi: Expr) -> Expr {
    let (prefix, ty) = storage(base);
    host_expr(
        &format!("{prefix}_slice"),
        vec![arrays::view(base.clone()), lo, hi],
        ty,
    )
}

pub(super) fn segment(base: &Expr, lo: Expr, hi: Expr) -> Expr {
    let (t, cap) = base.ty.sequence().unwrap();
    raw(base, lo, hi).array_view(Ty::Slice(Box::new(t.clone()), cap))
}

impl Scope<'_> {
    pub(super) fn replace_slice(&mut self, base: &Expr, lo: Expr, hi: Expr, value: Expr) -> Expr {
        let (prefix, ty) = storage(base);
        let join = |a, b| host_expr(&format!("{prefix}_append"), vec![a, b], ty.clone());
        let mut code = vec![];
        // Capture both operands in order. A dynamic length is a host
        // call. Only the pure equality can move past the prefix and
        // become a native Wasm condition. The saved end also avoids
        // repeating checked destination arithmetic on the suffix path.
        let hi = self.save(hi, &mut code);
        let end = if base.ty.array().is_some() {
            len(base)
        } else {
            self.save(len(base), &mut code)
        };
        let at_end = compare("==", hi.clone(), end);
        let head = raw(base, num(0), lo.clone());
        let tail = raw(base, hi, len(base));
        let middle = arrays::view(value);
        let first = select(
            compare("==", lo, num(0)),
            middle.clone(),
            join(head, middle),
        );
        // Materialize just the selected prefix once. For a fixed owner
        // the replacement has exactly the borrowed width. Growable
        // owners use the dynamic bound. A local slice keeps the backing
        // representation private and the actual length in its descriptor.
        let (element, cap) = base.ty.sequence_storage().unwrap();
        let view = first.array_view(Ty::Slice(Box::new(element.clone()), cap));
        let saved = arrays::view(self.save(view, &mut code));
        let result = select(at_end, saved.clone(), join(saved, tail));
        pattern::append(code, result.array_view(base.ty.clone()))
    }
}

pub(super) struct Bounds {
    pub start: u32,
    pub end: u32,
    pub(super) valid: Expr,
}

impl Bounds {
    pub(super) fn read(&self, base: Expr, optional: bool, code: &mut Code) -> Expr {
        let v = segment(&base, index(self.start), index(self.end));
        if optional {
            checked(self.valid.clone(), v)
        } else {
            require(code, self.valid.clone());
            v
        }
    }
}

impl Scope<'_> {
    pub(super) fn byte_string_width(&self, input: &E) -> Option<u32> {
        let input = match input {
            E::Path(_) => {
                let key = path(input).ok()?;
                if self.names.contains_key(&key) {
                    return None;
                }
                &self.defs.constants.get(&key)?.1
            }
            other => other,
        };
        match input {
            E::Lit(syn::ExprLit {
                lit: syn::Lit::ByteStr(s),
                ..
            }) => Some(s.value().len() as u32),
            _ => None,
        }
    }

    // An element of &[Val] must already be a Val. Giving the expression
    // a Val hint would insert an implicit conversion, including for
    // later array elements that follow a correctly typed first element.
    pub(super) fn native_element(&mut self, input: &E, element: &Ty) -> Res<Expr> {
        let typed = *element == Ty::U8 || (*element != Ty::Val && expr::bare(input));
        let value = self.expr(input, typed.then_some(element))?;
        if value.ty != *element || self.reference_depth(input) != 0 {
            return Err(format!("expected a {element:?} slice element"));
        }
        Ok(value)
    }

    // Coerce the Rust argument of an SDK function taking &[T]. A local
    // array uses the same host object as BytesN or Vec, but an SDK
    // collection does not itself dereference to a Rust slice.
    pub(super) fn native_slice(&mut self, arg: &E, element: Ty) -> Res<Expr> {
        let arg = borrows::strip(arg);
        let (input, exclusive) = match arg {
            E::Reference(r) => (borrows::strip(&r.expr), r.mutability.is_some()),
            _ => (arg, false),
        };
        let literal = self.byte_string_width(input);
        let value = match input {
            E::Array(a) => {
                arrays::bounded(a.elems.len() as u32)?;
                let items = a
                    .elems
                    .iter()
                    .map(|item| self.native_element(item, &element))
                    .collect::<Res<_>>()?;
                arrays::pack(element.clone(), items)
            }
            E::Repeat(r) if self.reference_depth(&r.expr) != 0 => {
                return Err(format!("expected a {element:?} slice element"))
            }
            E::Repeat(r) if element == Ty::U8 || (element != Ty::Val && expr::bare(&r.expr)) => {
                self.expr(
                    input,
                    Some(&Ty::Array(Box::new(element.clone()), unsigned(&r.len)?)),
                )?
            }
            _ if exclusive => self.mutable_place(arg)?.1,
            _ => {
                let hint = literal.map(|n| Ty::Array(Box::new(Ty::U8), n));
                self.expr(arg, hint.as_ref())?
            }
        };
        let borrowed = matches!(arg, E::Reference(_))
            || literal.is_some()
            || self.reference_depth(arg) > 0
            || (matches!(value.ty, Ty::Slice(..)) && !matches!(arg, E::Index(_)));
        let n = match &value.ty {
            Ty::Array(t, n) | Ty::Slice(t, n) if borrowed && **t == element => *n,
            Ty::HeapVec(t) if borrowed && **t == element => u32::MAX,
            _ => {
                return Err(format!(
                    "pass a borrowed &[{element:?}] or an array literal"
                ))
            }
        };
        let target = Ty::Slice(Box::new(element), n);
        Ok(if target == value.ty {
            value
        } else {
            value.array_view(target)
        })
    }

    pub(super) fn bind_shared_reference(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        // A byte string in a Rust let is already a borrowed array. Keep
        // the one-argument Rattle syntax's existing BytesN convention.
        if let (syn::Pat::Ident(_), Some(init)) = (&local.pat, &local.init) {
            if let Some(n) = self
                .byte_string_width(borrows::strip(&init.expr))
                .filter(|_| !self.defs.contracts.is_empty() && init.diverge.is_none())
            {
                let value = self.expr(&init.expr, Some(&Ty::Array(Box::new(Ty::U8), n)))?;
                self.bind_shared(&local.pat, value, 1, code)?;
                return Ok(true);
            }
        }
        let (syn::Pat::Type(p), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        let syn::Type::Reference(r) = &*p.ty else {
            return Ok(false);
        };
        if r.mutability.is_some() || init.diverge.is_some() {
            return Err("bind a shared reference directly to its value".into());
        }
        if matches!(&*r.elem,syn::Type::Path(t) if t.path.is_ident("str")) {
            let value = self.borrowed_text(&init.expr)?;
            self.remember_message(self.locals.len() as u32, &p.pat, &init.expr);
            self.bind_shared(&p.pat, value, 1, code)?;
            return Ok(true);
        }
        let syn::Type::Slice(slice) = &*r.elem else {
            let ty = self.local_type(&r.elem)?;
            ty.valid(self.defs)?;
            let value = self.expr(&init.expr, Some(&ty))?;
            self.bind_shared(&p.pat, value, 1, code)?;
            return Ok(true);
        };
        let element = self.local_type(&slice.elem)?;
        if !self.defs.contracts.is_empty() && matches!(element, Ty::U8 | Ty::Val) {
            let value = self.native_slice(&init.expr, element)?;
            self.bind_shared(&p.pat, value, 1, code)?;
            return Ok(true);
        }
        let mut input = &*init.expr;
        if let E::Reference(expr) = input {
            input = &expr.expr;
        }
        let hint = match input {
            E::Array(a) => Some(Ty::Array(Box::new(element.clone()), a.elems.len() as u32)),
            E::Repeat(rep) => Some(Ty::Array(Box::new(element.clone()), unsigned(&rep.len)?)),
            _ => None,
        };
        let mut value = self.expr(&init.expr, hint.as_ref())?;
        let (t, n) = value
            .ty
            .sequence()
            .ok_or("expected an array or slice initializer")?;
        if t != &element {
            return Err("slice element type does not match its initializer".into());
        }
        let target = Ty::Slice(Box::new(element), n);
        target.valid(self.defs)?;
        if value.ty != target {
            value = value.array_view(target);
        }
        self.bind_shared(&p.pat, value, 1, code)?;
        Ok(true)
    }

    pub(super) fn save_position(&mut self, value: Expr, code: &mut Code) -> u32 {
        let slot = self.locals.len() as u32;
        self.save(value, code);
        slot
    }

    pub(super) fn slice_range(
        &mut self,
        r: &syn::ExprRange,
        base: &Expr,
        code: &mut Code,
    ) -> Res<Bounds> {
        if matches!(base.ty, Ty::HeapDeque(_)) {
            return Err(
                "VecDeque indexes a single element. Use range or range_mut to iterate".into(),
            );
        }
        self.sequence_range(r, base, code)
    }

    pub(super) fn sequence_range(
        &mut self,
        r: &syn::ExprRange,
        base: &Expr,
        code: &mut Code,
    ) -> Res<Bounds> {
        let start = match &r.start {
            Some(x) => self.expr(x, Some(&Ty::U32))?,
            None => num(0),
        };
        let start = self.save_position(start, code);
        let last = match &r.end {
            Some(x) => self.expr(x, Some(&Ty::U32))?,
            None => len(base),
        };
        let mut end = self.save_position(last, code);
        let mut valid = flag(true);
        if matches!(r.limits, syn::RangeLimits::Closed(_)) {
            // get(..=usize::MAX) returns None without overflowing.
            valid = compare("<", index(end), num(u32::MAX));
            let exclusive = select(valid.clone(), calc("+", index(end), num(1)), num(0));
            end = self.save_position(exclusive, code);
        }
        let ordered = compare("<=", index(start), index(end));
        let fits = compare("<=", index(end), len(base));
        let valid = select(valid, select(ordered, fits, flag(false)), flag(false));
        Ok(Bounds { start, end, valid })
    }

    // Return the Option and the place selected by its success arm.
    pub(super) fn mutable_item(&mut self, e: &E) -> Res<Option<(Expr, views::View)>> {
        if let E::Call(c) = borrows::strip(e) {
            if matches!(
                path(&c.func).as_deref(),
                Ok("str::from_utf8_mut" | "core::str::from_utf8_mut" | "std::str::from_utf8_mut")
            ) && c.args.len() == 1
            {
                return self.utf8_mut(&c.args[0]).map(Some);
            }
        }
        let E::MethodCall(m) = e else { return Ok(None) };
        if detach::exclusive(m) {
            return self.detach(m, true).map(Some);
        }
        if m.method == "get_disjoint_mut" {
            let (value, views) = self.disjoint(m)?;
            return Ok(Some((value, views::View::Disjoint(views))));
        }
        if m.method == "peek_mut" && m.turbofish.is_none() && !self.spec {
            if let Some(view) = self.peek_view(m)? {
                return Ok(Some(view));
            }
            return self.priority_peek(m);
        }
        if let Some(chunk) = self.exclusive_chunk(m)? {
            return Ok(Some(chunk));
        }
        let name = m.method.to_string();
        if !matches!(
            name.as_str(),
            "first_mut" | "last_mut" | "get_mut" | "front_mut" | "back_mut"
        ) || m.turbofish.is_some()
        {
            return Ok(None);
        }
        if self.spec {
            return Err("mutable views belong in the contract body".into());
        }
        // OccupiedEntry and Pin return &mut V directly, without an Option.
        if name == "get_mut" && (self.entry_value_type(m).is_some() || self.pin_getter(m)) {
            return Ok(None);
        }
        let source = match views::slice(&m.receiver) {
            Some((_, false)) => return Err("a shared slice cannot yield mutable items".into()),
            Some((root, true)) => root,
            None => m.receiver.as_ref(),
        };
        let slot = self.writable(source)?;
        let base = self.get(slot);
        let base = if matches!(boxed::target(&base.ty), Ty::Array(..)) {
            boxed::peel(base)
        } else {
            base
        };
        let end = name == "front_mut" || name == "back_mut";
        if end && !matches!(base.ty, Ty::HeapDeque(_) | Ty::HeapList(_)) {
            return Ok(None);
        }
        if !end && matches!(base.ty, Ty::HeapList(_) | Ty::BinaryHeap(_)) {
            return Err("LinkedList has no indexed mutable access".into());
        }
        if name == "get_mut" && matches!(base.ty, Ty::HeapMap(..)) {
            return self.tree_mut(slot, m).map(Some);
        }
        if matches!(base.ty, Ty::Text(_) | Ty::OwnedText) && name == "get_mut" {
            let Some(E::Range(r)) = m.args.first().filter(|_| m.args.len() == 1) else {
                return Err("str::get_mut requires a byte range".into());
            };
            let (out, b) = self.text_window(slot, r, true)?;
            return Ok(Some((out, views::View::Window(slot, b.start, b.end))));
        }
        base.ty
            .sequence_storage()
            .ok_or("borrow an item from an array or slice")?;
        count(&name, m.args.len(), usize::from(name == "get_mut"))?;
        let mut code = vec![];
        if let Some(E::Range(range)) = m.args.first() {
            let bounds = self.slice_range(range, &base, &mut code)?;
            let out = bounds.read(base, true, &mut code);
            return Ok(Some((
                pattern::append(code, out),
                views::View::Window(slot, bounds.start, bounds.end),
            )));
        }
        let pos = match m.args.first() {
            Some(x) => self.expr(x, Some(&Ty::U32))?,
            None => edge_index(&base, name == "last_mut" || name == "back_mut"),
        };
        let pos = self.save_position(pos, &mut code);
        let valid = compare("<", index(pos), len(&base));
        let out = checked(valid, item(base, index(pos)));
        Ok(Some((
            pattern::append(code, out),
            views::View::Item(slot, pos),
        )))
    }
}

pub(super) fn assign(code: &mut Code, slot: u32, value: Expr) {
    code.extend(value.code);
    code.push(Step::Set(slot));
}

fn same_elements(base: &Expr, other: &Expr) -> Res<()> {
    let (t, _) = base.ty.sequence().unwrap();
    if !matches!(other.ty.sequence(),Some((u,_)) if u==t) {
        return Err("slice arguments must have the same element type".into());
    }
    Ok(())
}

fn ensure_length(code: &mut Code, base: &Expr, other: &Expr) {
    if base.ty != other.ty || base.ty.array().is_none() {
        require(code, compare("==", len(base), len(other)));
    }
}

impl Scope<'_> {
    pub(super) fn sequence_arg(
        &mut self,
        base: &Expr,
        mut input: &E,
        code: &mut Code,
    ) -> Res<Expr> {
        if let E::Reference(r) = input {
            input = &r.expr;
        }
        let (t, _) = base.ty.sequence().unwrap();
        let hint = match input {
            E::Array(a) => Some(Ty::Array(Box::new(t.clone()), a.elems.len() as u32)),
            E::Repeat(r) => Some(Ty::Array(Box::new(t.clone()), unsigned(&r.len)?)),
            _ => None,
        };
        let value = self.expr(input, hint.as_ref())?;
        same_elements(base, &value)?;
        Ok(self.save(value, code))
    }

    pub(super) fn prefix_or_suffix(
        &mut self,
        base: &Expr,
        input: &E,
        op: &str,
        code: &mut Code,
    ) -> Res<Expr> {
        let other = self.sequence_arg(base, input, code)?;
        let n = base
            .ty
            .sequence()
            .unwrap()
            .1
            .min(other.ty.sequence().unwrap().1);
        arrays::bounded(n)?;
        let suffix = matches!(op, "ends_with" | "strip_suffix");
        let split = if suffix {
            calc("-", len(base), len(&other))
        } else {
            len(&other)
        };
        let mut equal = flag(true);
        for i in (0..n).rev() {
            let pos = if suffix {
                calc("+", split.clone(), num(i))
            } else {
                num(i)
            };
            let test = compare("==", item(base.clone(), pos), item(other.clone(), num(i)));
            let check = select(test, equal, flag(false));
            equal = if other.ty.array().is_some() {
                check
            } else {
                select(compare("<", num(i), len(&other)), check, flag(true))
            }
        }
        let matches = select(compare("<=", len(&other), len(base)), equal, flag(false));
        if op.starts_with("strip_") {
            let rest = if suffix {
                segment(base, num(0), split)
            } else {
                segment(base, split, len(base))
            };
            Ok(checked(matches, rest))
        } else {
            Ok(matches)
        }
    }

    pub(super) fn slice_update(
        &mut self,
        base: &Expr,
        slot: u32,
        op: &str,
        args: &[&E],
        code: &mut Code,
    ) -> Res<Expr> {
        let (t, n) = base.ty.sequence().unwrap();
        match (op, args) {
            ("sort_unstable" | "sort_unstable_by" | "sort_unstable_by_key", _) => {
                self.loaned.insert(slot);
                let sorted = self.slice_sort(base, slot, op, args, code)?;
                self.loaned.remove(&slot);
                Ok(sorted)
            }
            ("copy_from_slice" | "clone_from_slice", [arg]) => {
                let source = self.sequence_arg(base, arg, code)?;
                ensure_length(code, base, &source);
                Ok(source.array_view(base.ty.clone()))
            }
            ("swap_with_slice", [arg]) => {
                let (other, source) = self.mutable_place(arg)?;
                if other.slot == slot {
                    return Err("swap_with_slice needs two distinct receivers".into());
                }
                let source = self.save(source, code);
                same_elements(base, &source)?;
                ensure_length(code, base, &source);
                other.store(self, base.clone().array_view(source.ty.clone()), code);
                Ok(source.array_view(base.ty.clone()))
            }
            ("rotate_left" | "rotate_right", [count]) => {
                let count = self.expr(count, Some(&Ty::U32))?;
                let amount = self.save(count, code);
                require(code, compare("<=", amount.clone(), len(base)));
                let pivot = if op == "rotate_left" {
                    amount
                } else {
                    calc("-", len(base), amount)
                };
                let right = raw(base, pivot.clone(), len(base));
                let left = raw(base, num(0), pivot);
                let (prefix, ty) = storage(base);
                Ok(
                    host_expr(&format!("{prefix}_append"), vec![right, left], ty)
                        .array_view(base.ty.clone()),
                )
            }
            ("copy_within", [E::Range(range), destination]) => {
                let range = self.slice_range(range, base, code)?;
                let position = self.expr(destination, Some(&Ty::U32))?;
                let start = self.save(position, code);
                let source = range.read(base.clone(), false, code);
                let count = calc("-", index(range.end), index(range.start));
                // Both source and destination read the original object.
                // Overlap has the same behavior as memmove.
                require(
                    code,
                    compare("<=", start.clone(), calc("-", len(base), count.clone())),
                );
                let end = calc("+", start.clone(), count);
                Ok(self.replace_slice(base, start, end, source))
            }
            ("reverse", []) => {
                arrays::bounded(n)?;
                if n < 2 {
                    return Ok(base.clone());
                }
                // The window keeps its width across all exchanges. Compute
                // the matching high index only after both ends are live:
                // a shorter window could underflow even on the first pair.
                let size = self.save(len(base), code);
                for i in 0..(n / 2) {
                    let lo = num(i);
                    let mut pair = vec![];
                    let hi = self.save(calc("-", size.clone(), num(i + 1)), &mut pair);
                    let first = item(base.clone(), lo.clone());
                    let last = item(base.clone(), hi.clone());
                    let swapped = arrays::put(arrays::put(base.clone(), lo, last), hi, first);
                    let valid = compare("<", num(2 * i + 1), size.clone());
                    let exchange = pattern::append(pair, swapped);
                    assign(code, slot, select(valid, exchange, base.clone()));
                }
                Ok(base.clone())
            }
            ("fill" | "fill_with", [input]) => {
                arrays::bounded(n)?;
                let value = if op == "fill" {
                    let value = self.expr(input, Some(t))?;
                    self.save(value, code)
                } else {
                    self.loaned.insert(slot);
                    let result =
                        self.callback_with_setup(input, vec![], &[], Some(t), Some(code))?;
                    self.loaned.remove(&slot);
                    result
                };
                if (expr::cost(&value.code) + 12) * n as usize > 16_384 {
                    return Err("slice callback expands to too many instructions".into());
                }
                if base.ty.array().is_some() {
                    return Ok(arrays::pack(t.clone(), vec![value; n as usize]));
                }
                for i in 0..n {
                    let next = arrays::put(base.clone(), num(i), value.clone());
                    let valid = compare("<", num(i), len(base));
                    assign(code, slot, select(valid, next, base.clone()));
                }
                Ok(base.clone())
            }
            _ => Err("invalid array mutation arguments".into()),
        }
    }
}
