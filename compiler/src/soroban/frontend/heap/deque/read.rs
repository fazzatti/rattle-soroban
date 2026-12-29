//! Rust's deque search selects one physical slice. Drain removes the
//! selected interval before the caller observes the resulting owner.
use super::*;
use iterators::Local;

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn deque_slot(&self, receiver: &E) -> Option<u32> {
        let slot = self.names.get(&path(borrows::strip(receiver)).ok()?)?.0;
        matches!(self.locals[slot as usize], Ty::HeapDeque(_)).then_some(slot)
    }

    pub(in crate::soroban::frontend::heap) fn deque_query(
        &mut self,
        m: &Call,
    ) -> Res<Option<Expr>> {
        let op = m.method.to_string();
        if !matches!(
            op.as_str(),
            "contains"
                | "binary_search"
                | "binary_search_by"
                | "binary_search_by_key"
                | "partition_point"
        ) || m.turbofish.is_some()
        {
            return Ok(None);
        }
        let slot = self.deque_slot(&m.receiver).or_else(|| {
            if op != "contains" {
                return None;
            }
            let &(slot, _) = self.names.get(&path(borrows::strip(&m.receiver)).ok()?)?;
            matches!(self.locals[slot as usize], Ty::HeapList(_)).then_some(slot)
        });
        let Some(slot) = slot else {
            return Ok(None);
        };
        self.available(slot)?;
        let mut code = vec![];
        let base = self.get(slot);
        let v = if op == "contains" {
            count(&op, m.args.len(), 1)?;
            if self.reference_depth(&m.args[0]) == 0 {
                return Err("contains needs a borrowed element".into());
            }
            let needle = self.expr(&m.args[0], Some(base.ty.sequence_storage().unwrap().0))?;
            let target = self.save(needle, &mut code);
            let n = self.save(len(&base), &mut code);
            let index = Local::new(self, num(0), &mut code);
            let found = Local::new(self, Expr::literal(Ty::Bool, 0), &mut code);
            let test = select(
                found.get(),
                Expr::literal(Ty::Bool, 0),
                compare("<", index.get(), n),
            );
            let same = self.arithmetic("==", item(base, index.get()), target)?;
            let mut body = found.set(same);
            body.extend(index.set(calc("+", index.get(), num(1))));
            body.extend(Expr::void().code);
            code.extend(expr::bounded(test.code, body, expr::loop_bound(&m.attrs)?)?);
            code.push(Step::Drop);
            found.get()
        } else {
            let cut = self.deque_cut(&m.receiver)?;
            let args = m.args.iter().collect::<Args>();
            self.slice_search(&base, &op, &args, Some(cut), &mut code)?
        };
        Ok(Some(append(code, v)))
    }

    pub(in crate::soroban::frontend) fn drain_deque(&mut self, slot: u32, m: &Call) -> Res<Expr> {
        self.writable(&m.receiver)?;
        count("drain", m.args.len(), 1)?;
        let E::Range(range) = borrows::strip(&m.args[0]) else {
            return Err("drain needs a Rust range".into());
        };
        let base = self.get(slot);
        let t = base.ty.sequence().unwrap().0;
        let mut code = vec![];
        let bounds = self.sequence_range(range, &base, &mut code)?;
        require(&mut code, bounds.valid);
        let ring = Ring::capture(self, slot, &mut code)?;
        let start = self.get(bounds.start);
        let end = self.get(bounds.end);
        let removed = raw(&base, start.clone(), end.clone()).array_view(ty(t));
        let removed = self.save(removed, &mut code);
        let next = if range.start.is_none() && range.end.is_none() {
            empty(t).array_view(base.ty.clone())
        } else if range.start.is_none() {
            raw(&base, end.clone(), ring.len.clone()).array_view(base.ty.clone())
        } else if range.end.is_none() {
            raw(&base, num(0), start.clone()).array_view(base.ty.clone())
        } else {
            self.replace_slice(&base, start.clone(), end.clone(), empty(t))
        };
        // alloc 1.96 Drain's drop guard skips all moves for zero-sized
        // elements, even on a full drain. Subsequent slices see that head.
        if position::stride(t)? != 0 {
            let width = self.save(calc("-", end.clone(), start.clone()), &mut code);
            let suffix = calc("-", ring.len.clone(), end);
            // An equal-length tie moves the suffix. A full drain, unlike
            // truncate(0), resets the physical head.
            let shift = select(
                compare("<", start, suffix),
                ring.shifted(self, width.clone(), true),
                self.get(ring.head),
            );
            assign(
                &mut code,
                ring.head,
                select(compare("==", width, ring.len), num(0), shift),
            );
        }
        assign(&mut code, slot, next);
        self.write_back(slot, &mut code);
        Ok(append(code, removed))
    }
}
