//! Appending to a persistent vector creates a replacement value. Rust
//! 1.95 also lets the caller retain a mutable reference to the new item.
//! Keep its original index stable until the exclusive reference expires.
use super::*;
use borrows::Place;
use iterators::Local;

impl Scope<'_> {
    pub(super) fn heap_insert(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &syn::ExprMethodCall,
        borrow: bool,
    ) -> Res<(Expr, Expr)> {
        let base = self.get(slot);
        let mut code = vec![];
        let op = m.method.to_string();
        let insert = matches!(op.as_str(), "insert" | "insert_mut");
        count(&op, m.args.len(), if insert { 2 } else { 1 })?;
        let arg = &m.args[usize::from(insert)];
        if self.undecided(&m.receiver) {
            let value = self.expr(arg, None)?;
            self.inference.constrain(&base, &ty(&value.ty));
            return Err("give the alloc vector an element type".into());
        }
        let pos = if insert {
            let i = self.expr(&m.args[0], Some(&Ty::U32))?;
            Some(self.save(i, &mut code))
        } else {
            None
        };
        let value = self.expr(arg, Some(t))?;
        let value = self.save(value, &mut code);
        let (at, next) = if let Some(pos) = pos {
            require(&mut code, compare("<=", pos.clone(), len(&base)));
            let (prefix, repr) = storage(&base);
            let updated = host_expr(
                &format!("{prefix}_insert"),
                vec![view(base.clone()), pos.clone(), word(value.clone())],
                repr,
            );
            (pos, updated.array_view(base.ty.clone()))
        } else {
            // A returned reference prevents further structural changes
            // until its last use, so the inserted item remains last.
            (calc("-", len(&base), num(1)), pushed(base, value.clone()))
        };
        assign(&mut code, slot, next);
        self.grow_capacity(slot, &mut code)?;
        let out = if borrow {
            self.write_back(slot, &mut code);
            value
        } else {
            Expr::void()
        };
        Ok((at, append(code, out)))
    }

    pub(in crate::soroban::frontend) fn inserted_element(
        &mut self,
        m: &syn::ExprMethodCall,
    ) -> Res<Option<(Place, Expr)>> {
        if self.spec || m.turbofish.is_some() {
            return Ok(None);
        }
        let Some(&(slot, _)) = path(borrows::strip(&m.receiver))
            .ok()
            .as_ref()
            .and_then(|s| self.names.get(s))
        else {
            return Ok(None);
        };
        if let Ty::HeapList(t) = self.locals[slot as usize].clone() {
            if !matches!(
                m.method.to_string().as_str(),
                "push_front_mut" | "push_back_mut"
            ) {
                return Ok(None);
            }
            self.writable(&m.receiver)?;
            let (pos, value) = self.list_push(slot, &t, m, true)?;
            return Ok(Some((Place::element(slot, pos), value)));
        }
        if let Ty::HeapDeque(t) = self.locals[slot as usize].clone() {
            if !deque::updates(&m.method.to_string()) {
                return Ok(None);
            }
            self.writable(&m.receiver)?;
            return self.deque_access(slot, &t, m).map(Some);
        }
        let Ty::HeapVec(t) = self.locals[slot as usize].clone() else {
            return Ok(None);
        };
        if m.method != "push_mut" && m.method != "insert_mut" {
            return Ok(None);
        }
        self.writable(&m.receiver)?;
        let (index, value) = self.heap_insert(slot, &t, m, true)?;
        Ok(Some((Place::element(slot, index), value)))
    }

    pub(super) fn resize_heap(&mut self, slot: u32, t: &Ty, m: &syn::ExprMethodCall) -> Res<Expr> {
        let mut code = vec![];
        let base = self.get(slot);
        let limit =
            expr::loop_bound(&m.attrs)?.or_else(|| unsigned(&m.args[0]).ok().filter(|n| *n <= 64));
        let length = self.expr(&m.args[0], Some(&Ty::U32))?;
        let target = self.save(length, &mut code);
        let input = &m.args[1];
        let expected = (!self.undecided(&m.receiver)).then_some(t);
        let value = if m.method == "resize" {
            // An eager argument runs once, even when truncating.
            let value = self.expr(input, expected)?;
            self.save(value, &mut code)
        } else {
            self.loaned.insert(slot);
            let value = if let Some(id) = path(input).ok().filter(|id| id.ends_with("::default")) {
                self.call(&id, vec![], expected)?
            } else {
                self.callback_with_setup(input, vec![], &[], expected, Some(&mut code))?
            };
            self.loaned.remove(&slot);
            value
        };
        if expected.is_none() {
            let target = if matches!(base.ty, Ty::HeapDeque(_)) {
                Ty::HeapDeque(Box::new(value.ty))
            } else {
                ty(&value.ty)
            };
            self.inference.constrain(&base, &target);
            return Err("give the alloc vector an element type".into());
        }
        self.reserve_resize(slot, t, target.clone(), &m.args[0], &mut code)?;
        // Grow only when needed and keep the requested prefix. The
        // loop exit establishes that this slice exists. Making its end
        // explicit also preserves the length in the arithmetic projection.
        let test = compare("<", len(&base), target.clone());
        let mut body = vec![];
        assign(&mut body, slot, pushed(base.clone(), value));
        body.extend(Expr::void().code);
        code.extend(expr::bounded(test.code, body, limit)?);
        let part = raw(&base, num(0), target).array_view(base.ty.clone());
        assign(&mut code, slot, part);
        Ok(Expr { ty: Ty::Void, code })
    }

    pub(super) fn flatten_heap(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        let mut code = vec![];
        let limit = expr::loop_bound(&m.attrs)?;
        let source = self.expr(&m.receiver, None)?;
        let (elem, width) = match &source.ty {
            Ty::HeapVec(t) => t.array(),
            _ => None,
        }
        .ok_or("into_flattened requires an alloc vector of fixed arrays")?;
        if let Some(&(owner, _)) = path(borrows::strip(&m.receiver))
            .ok()
            .as_ref()
            .and_then(|s| self.names.get(s))
        {
            self.consume_allocation(owner)?;
        }
        let target = empty(elem);
        if width == 0 {
            code.extend(source.code);
            code.push(Step::Drop);
            return Ok(append(code, target));
        }
        let (prefix, repr) = storage(&target);
        let out = Local::new(self, target, &mut code);
        let base = self.save(source, &mut code);
        let i = Local::new(self, num(0), &mut code);
        let test = compare("<", i.get(), len(&base));
        let row = item(base, i.get()).array_view(repr.clone());
        let next = host_expr(
            &format!("{prefix}_append"),
            vec![view(out.get()), row],
            repr,
        );
        let mut body = out.set(next.array_view(out.get().ty));
        body.extend(i.set(calc("+", i.get(), num(1))));
        body.extend(Expr::void().code);
        code.extend(expr::bounded(test.code, body, limit)?);
        code.push(Step::Drop);
        Ok(append(code, out.get()))
    }
}
