//! A direct collect exhausts the iterator before the next expression.
//! A dropped Drain or Splice still removes its full range. A dropped
//! ExtractIf has not inspected a single element and leaves it intact.
use super::*;

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn heap_terminal(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        if self.spec {
            return Ok(None);
        }
        if let Some(value) = self.deque_query(m)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.priority_terminal(m)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.heap_conversion(m)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.capacity_observer(m)? {
            return Ok(Some(value));
        }
        if m.method == "as_mut_slice" && m.turbofish.is_none() && m.args.is_empty() {
            let Ok(slot) = self.writable(&m.receiver) else {
                return Ok(None);
            };
            let ty = match &self.locals[slot as usize] {
                Ty::HeapVec(t) => Ty::Slice(t.clone(), u32::MAX),
                Ty::Array(t, n) => Ty::Slice(t.clone(), *n),
                _ => return Ok(None),
            };
            return Ok(Some(self.get(slot).array_view(ty)));
        }
        if m.method == "into_flattened" && m.turbofish.is_none() {
            count("into_flattened", m.args.len(), 0)?;
            return self.flatten_heap(m).map(Some);
        }
        if m.method == "collect" {
            if let E::MethodCall(source) = borrows::strip(&m.receiver) {
                return self.heap_range(source, Some((m, hint)));
            }
        }
        Ok(None)
    }

    pub(in crate::soroban::frontend) fn heap_range(
        &mut self,
        m: &syn::ExprMethodCall,
        collect: Option<(&syn::ExprMethodCall, Option<&Ty>)>,
    ) -> Res<Option<Expr>> {
        let op = m.method.to_string();
        if !matches!(op.as_str(), "drain" | "splice" | "extract_if") || m.turbofish.is_some() {
            return Ok(None);
        }
        let Some(&(slot, _)) = path(borrows::strip(&m.receiver))
            .ok()
            .as_ref()
            .and_then(|n| self.names.get(n))
        else {
            return Ok(None);
        };
        let base = self.get(slot);
        if op == "drain" && base.ty == Ty::OwnedText {
            if let Some((terminal, hint)) = collect {
                if !self.collect_drained_text(terminal, hint)? {
                    return Ok(None);
                }
            }
            return self.drain_text(m).map(Some);
        }
        if op == "extract_if" && matches!(base.ty, Ty::HeapMap(..) | Ty::HeapSet(_)) {
            return self.extract_tree(slot, m, collect).map(Some);
        }
        if let Ty::HeapList(t) = &base.ty {
            if op != "extract_if" {
                return Ok(None);
            }
            return self.extract_list(slot, t, m, collect).map(Some);
        }
        if let Ty::HeapDeque(t) | Ty::BinaryHeap(t) = &base.ty {
            if op != "drain" {
                return Ok(None);
            }
            let removed = if matches!(base.ty, Ty::BinaryHeap(_)) {
                self.drain_priority(slot, m)?
            } else {
                self.drain_deque(slot, m)?
            };
            if let Some((terminal, hint)) = collect {
                count("collect", terminal.args.len(), 0)?;
                let params = terminal
                    .turbofish
                    .as_ref()
                    .map(|g| g.args.iter().collect::<Vec<_>>())
                    .unwrap_or_default();
                let target = self.collect_sequence(&params, hint, t)?;
                if target != removed.ty {
                    return Ok(Some(removed.array_view(target)));
                }
            }
            return Ok(Some(removed));
        }
        let Ty::HeapVec(t) = &base.ty else {
            return Ok(None);
        };
        self.writable(&m.receiver)?;
        count(&op, m.args.len(), if op == "drain" { 1 } else { 2 })?;
        let E::Range(range) = borrows::strip(&m.args[0]) else {
            return Err(format!("{op} needs a Rust range"));
        };
        let (target, attrs) = if let Some((terminal, hint)) = collect {
            count("collect", terminal.args.len(), 0)?;
            let params = terminal
                .turbofish
                .as_ref()
                .map(|g| g.args.iter().collect::<Vec<_>>())
                .unwrap_or_default();
            (
                Some(self.collect_sequence(&params, hint, t)?),
                &terminal.attrs,
            )
        } else {
            (None, &m.attrs)
        };
        let limit = expr::loop_bound(attrs)?;
        let mut code = vec![];
        // A full range already has the required representation. Avoid
        // slicing and reassembling a copy of the same host object.
        let (bounds, source) = if range.start.is_none() && range.end.is_none() {
            (None, base.clone())
        } else {
            let bounds = self.slice_range(range, &base, &mut code)?;
            let source = bounds
                .read(base.clone(), false, &mut code)
                .array_view(base.ty.clone());
            (Some(bounds), source)
        };
        let selected = self.save_position(source, &mut code);
        self.loaned.insert(slot);
        let (replacement, removed) = if op == "drain" {
            (empty(t), self.get(selected))
        } else if op == "splice" {
            let input = borrows::strip(&m.args[1]);
            self.check_extension(slot, input)?;
            let count = match input {
                E::Array(a) => Some(a.elems.len() as u32),
                E::Repeat(r) => Some(unsigned(&r.len)?),
                _ => None,
            };
            let replacement = if let Some(n) = count {
                // An owned fixed array is an exact, side-effect-free
                // traversal once its elements are evaluated.
                let value = self.heap_from(input, Some(t))?;
                if limit.is_some_and(|bound| n > bound) {
                    return Err("splice replacement exceeds its bound".into());
                }
                self.save(value, &mut code)
            } else {
                let new = self.save_position(empty(t), &mut code);
                code.extend(self.extend_heap(new, input, limit, false)?.code);
                code.push(Step::Drop);
                self.get(new)
            };
            (replacement, self.get(selected))
        } else {
            let dest = self.save_position(empty(t), &mut code);
            let walk = self.keep_elements(selected, t, m, collect.map(|_| dest), limit)?;
            code.extend(walk.code);
            code.push(Step::Drop);
            (self.get(selected), self.get(dest))
        };
        self.loaned.remove(&slot);
        let next = match bounds {
            None => replacement,
            Some(b) if op == "drain" && range.start.is_none() => {
                raw(&base, self.get(b.end), len(&base)).array_view(base.ty.clone())
            }
            Some(b) if op == "drain" && range.end.is_none() => {
                raw(&base, num(0), self.get(b.start)).array_view(base.ty.clone())
            }
            Some(b) => self.replace_slice(&base, self.get(b.start), self.get(b.end), replacement),
        };
        assign(&mut code, slot, next);
        if op == "splice" {
            self.grow_capacity(slot, &mut code)?;
        }
        self.write_back(slot, &mut code);
        let result = match target {
            Some(t) if t != removed.ty => removed.array_view(t),
            Some(_) => removed,
            None => Expr::void(),
        };
        Ok(Some(append(code, result)))
    }
}

impl Scope<'_> {
    // A dynamically sized slice has no compile-time array to reverse.
    // Read both sides before either write becomes visible, advancing by
    // one pair per iteration and leaving an odd middle element alone.
    pub(in crate::soroban::frontend) fn reverse_heap(
        &mut self,
        slot: u32,
        m: &syn::ExprMethodCall,
    ) -> Res<Expr> {
        let bound = expr::loop_bound(&m.attrs)?;
        let base = self.get(slot);
        let mut code = vec![];
        let n = self.save(len(&base), &mut code);
        let halfway = self.save(calc("/", n.clone(), num(2)), &mut code);
        let cursor = self.save_position(num(0), &mut code);
        let i = self.get(cursor);
        let test = compare("<", i.clone(), halfway);
        let mut body = vec![];
        let j = self.save(calc("-", calc("-", n, num(1)), i.clone()), &mut body);
        let left = item(base.clone(), i.clone());
        let right = item(base.clone(), j.clone());
        let next = arrays::put(arrays::put(base, i.clone(), right), j, left);
        assign(&mut body, slot, next);
        assign(&mut body, cursor, calc("+", i, num(1)));
        body.extend(Expr::void().code);
        code.extend(expr::bounded(test.code, body, bound)?);
        Ok(Expr { ty: Ty::Void, code })
    }
}
