//! VecDeque logical edits use the same persistent host sequences as Vec.
//! Track the physical ring independently because as_slices exposes its gap.
mod read;
mod ring;
use super::*;
use borrows::Place;
use ring::Ring;
use syn::ExprMethodCall as Call;

pub(in crate::soroban::frontend) fn updates(op: &str) -> bool {
    matches!(
        op,
        "push_front"
            | "push_back"
            | "push_front_mut"
            | "push_back_mut"
            | "insert"
            | "insert_mut"
            | "pop_front"
            | "pop_back"
            | "pop_front_if"
            | "pop_back_if"
            | "remove"
            | "swap_remove_front"
            | "swap_remove_back"
            | "clear"
            | "swap"
            | "rotate_left"
            | "rotate_right"
            | "reserve"
            | "reserve_exact"
            | "try_reserve"
            | "try_reserve_exact"
            | "shrink_to"
            | "shrink_to_fit"
            | "truncate"
            | "split_off"
            | "append"
            | "retain"
            | "retain_mut"
            | "resize"
            | "resize_with"
            | "extend"
            | "make_contiguous"
    )
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn deque_cut(&self, input: &E) -> Res<Expr> {
        let slot = self
            .names
            .get(&path(borrows::strip(input))?)
            .ok_or("use a named VecDeque")?
            .0;
        if !matches!(self.locals[slot as usize], Ty::HeapDeque(_)) {
            return Err("as_slices requires a VecDeque".into());
        }
        let h = self.get(self.deque_head(slot)?);
        Ok(calc(
            "min",
            len(&self.get(slot)),
            calc("-", self.capacity_of(slot)?, h),
        ))
    }

    fn deque_insert(&mut self, slot: u32, t: &Ty, m: &Call, borrow: bool) -> Res<(Expr, Expr)> {
        let op = m.method.to_string();
        let insert = op.starts_with("insert");
        let front = op.starts_with("push_front");
        count(&op, m.args.len(), 1 + usize::from(insert))?;
        let base = self.get(slot);
        let mut code = vec![];
        let arg = &m.args[usize::from(insert)];
        if self.undecided(&m.receiver) {
            let v = self.expr(arg, None)?;
            self.inference
                .constrain(&base, &Ty::HeapDeque(Box::new(v.ty)));
            return Err("give the VecDeque an element type".into());
        }
        let pos = if insert {
            let index = self.expr(&m.args[0], Some(&Ty::U32))?;
            Some(self.save(index, &mut code))
        } else {
            front.then(|| num(0))
        };
        let value = self.expr(arg, Some(t))?;
        let value = self.save(value, &mut code);
        let ring = Ring::capture(self, slot, &mut code)?;
        let (at, next) = if let Some(at) = pos {
            if insert {
                require(&mut code, compare("<=", at.clone(), ring.len.clone()));
            }
            let (prefix, repr) = storage(&base);
            let next = host_expr(
                &format!("{prefix}_insert"),
                vec![view(base.clone()), at.clone(), word(value.clone())],
                repr,
            );
            (at, next.array_view(base.ty))
        } else {
            (ring.len.clone(), pushed(base, value.clone()))
        };
        assign(&mut code, slot, next);
        // A successful insertion grows by exactly one. Reuse the old
        // length captured for physical relocation instead of crossing
        // the host boundary a second time.
        self.grow_to_length(slot, Some(calc("+", ring.len.clone(), num(1))), &mut code)?;
        ring.reallocate(self, slot, false, &mut code)?;
        if insert || front {
            let head = ring.prepend(self, slot)?;
            let next = if insert {
                let after = calc("-", ring.len, at.clone());
                select(compare("<", after, at.clone()), self.get(ring.head), head)
            } else {
                head
            };
            assign(&mut code, ring.head, next);
        }
        let result = if borrow {
            self.write_back(slot, &mut code);
            value
        } else {
            Expr::void()
        };
        Ok((at, append(code, result)))
    }

    fn deque_pop(&mut self, slot: u32, m: &Call, op: &str) -> Res<Expr> {
        let conditional = op.ends_with("_if");
        let indexed = !op.starts_with("pop_");
        let front = op.contains("front");
        count(op, m.args.len(), usize::from(conditional || indexed))?;
        let mut init = vec![];
        let index = if indexed {
            let index = self.expr(&m.args[0], Some(&Ty::U32))?;
            Some(self.save(index, &mut init))
        } else {
            None
        };
        let base = self.get(slot);
        let ring = Ring::capture(self, slot, &mut init)?;
        let last = calc("-", ring.len.clone(), num(1));
        let edge = if front { num(0) } else { last.clone() };
        let valid = compare(
            "<",
            index.clone().unwrap_or_else(|| num(0)),
            ring.len.clone(),
        );
        let at = index.unwrap_or_else(|| edge.clone());
        let mut body = vec![];
        let current = self.save_position(item(base.clone(), at.clone()), &mut body);
        let remove = if conditional {
            self.loaned.insert(slot);
            let keep = self.inline(
                &m.args[0],
                vec![self.get(current)],
                &[1],
                Some(&Ty::Bool),
                Some(&mut init),
                Some(Place::whole(current)),
            )?;
            self.loaned.remove(&slot);
            self.save(keep, &mut body)
        } else {
            Expr::literal(Ty::Bool, 1)
        };
        let next = if op == "remove" {
            let (prefix, repr) = storage(&base);
            host_expr(
                &format!("{prefix}_del"),
                vec![view(base.clone()), at.clone()],
                repr,
            )
        } else {
            let v = if indexed {
                arrays::put(base.clone(), at.clone(), item(base.clone(), edge))
            } else {
                base.clone()
            };
            if front {
                raw(&v, num(1), ring.len.clone())
            } else {
                raw(&v, num(0), last.clone())
            }
        }
        .array_view(base.ty.clone());
        if front || op == "remove" {
            let shift = if op == "remove" {
                compare(">=", calc("-", last, at.clone()), at.clone())
            } else {
                remove.clone()
            };
            assign(
                &mut body,
                ring.head,
                select(shift, ring.shifted(self, num(1), true), self.get(ring.head)),
            );
        }
        let next = if conditional {
            select(
                remove.clone(),
                next,
                arrays::put(base, at, self.get(current)),
            )
        } else {
            next
        };
        assign(&mut body, slot, next);
        let result = slices::checked(remove, self.get(current));
        let absent = outcomes::absent(None, &result.ty);
        Ok(append(init, select(valid, append(body, result), absent)))
    }

    fn deque_contiguous(&mut self, slot: u32, t: &Ty, m: &Call) -> Res<(Place, Expr)> {
        count("make_contiguous", m.args.len(), 0)?;
        let mut code = vec![];
        let ring = Ring::capture(self, slot, &mut code)?;
        ring.contiguous(self, &mut code, position::stride(t)? == 0);
        let lo = self.save_position(num(0), &mut code);
        let hi = self.save_position(ring.len, &mut code);
        let value = self
            .get(slot)
            .array_view(Ty::Slice(Box::new(t.clone()), u32::MAX));
        Ok((Place::window(slot, lo, hi), append(code, value)))
    }

    pub(in crate::soroban::frontend) fn deque_access(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &Call,
    ) -> Res<(Place, Expr)> {
        if m.method == "make_contiguous" {
            return self.deque_contiguous(slot, t, m);
        }
        let (index, value) = self.deque_insert(slot, t, m, true)?;
        Ok((Place::element(slot, index), value))
    }

    pub(in crate::soroban::frontend) fn deque_update(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &Call,
    ) -> Res<Expr> {
        let op = m.method.to_string();
        let id = op.as_str();
        let base = self.get(slot);
        let mut code = vec![];
        match id {
            "push_front" | "push_back" | "push_front_mut" | "push_back_mut" | "insert"
            | "insert_mut" => {
                return Ok(self.deque_insert(slot, t, m, id.ends_with("_mut"))?.1);
            }
            "pop_front" | "pop_back" | "pop_front_if" | "pop_back_if" | "remove"
            | "swap_remove_front" | "swap_remove_back" => return self.deque_pop(slot, m, id),
            "make_contiguous" => return Ok(self.deque_contiguous(slot, t, m)?.1),
            "reserve" | "reserve_exact" | "try_reserve" | "try_reserve_exact" | "shrink_to"
            | "shrink_to_fit" => {
                let ring = Ring::capture(self, slot, &mut code)?;
                let v = self.manage_capacity(slot, t, m)?;
                let result = self.save(v, &mut code);
                ring.reallocate(self, slot, id.starts_with("shrink"), &mut code)?;
                return Ok(append(code, result));
            }
            "rotate_left" | "rotate_right" => {
                count(id, m.args.len(), 1)?;
                let v = self.expr(&m.args[0], Some(&Ty::U32))?;
                let n = self.save(v, &mut code);
                let ring = Ring::capture(self, slot, &mut code)?;
                require(&mut code, compare("<=", n.clone(), ring.len.clone()));
                let left = id == "rotate_left";
                assign(&mut code, ring.head, ring.rotate(self, n.clone(), left));
                let mid = if left {
                    n
                } else {
                    calc("-", ring.len.clone(), n)
                };
                let mid = self.save(mid, &mut code);
                let (prefix, repr) = storage(&base);
                let rotated = host_expr(
                    &format!("{prefix}_append"),
                    vec![raw(&base, mid.clone(), ring.len), raw(&base, num(0), mid)],
                    repr,
                );
                assign(&mut code, slot, rotated.array_view(base.ty));
            }
            "swap" => return self.array_mutate(base, slot, m),
            "clear" => {
                count(id, m.args.len(), 0)?;
                assign(&mut code, slot, empty(t).array_view(base.ty));
                assign(&mut code, self.deque_head(slot)?, num(0));
            }
            "append" | "extend" | "resize" | "resize_with" => {
                let ring = Ring::capture(self, slot, &mut code)?;
                let result = if id == "append" {
                    count(id, m.args.len(), 1)?;
                    let (other, source) = self.mutable_place(&m.args[0])?;
                    if other.slot == slot {
                        return Err("append needs distinct VecDeque owners".into());
                    }
                    self.inference.constrain(&base, &source.ty);
                    self.inference.constrain(&source, &base.ty);
                    let source = self.save(source.expect(&base.ty)?, &mut code);
                    other.store(self, empty(t).array_view(base.ty.clone()), &mut code);
                    assign(&mut code, self.deque_head(other.slot)?, num(0));
                    let (prefix, repr) = storage(&base);
                    let next = host_expr(
                        &format!("{prefix}_append"),
                        vec![view(base.clone()), view(source)],
                        repr,
                    );
                    assign(&mut code, slot, next.array_view(base.ty));
                    Expr::void()
                } else {
                    self.heap_update(slot, t, base, m)?
                        .ok_or_else(|| format!("invalid VecDeque {op} arguments"))?
                };
                code.extend(result.code);
                code.push(Step::Drop);
                if matches!(id, "append" | "extend") {
                    self.grow_capacity(slot, &mut code)?;
                }
                ring.reallocate(self, slot, false, &mut code)?;
            }
            _ => {
                return self
                    .heap_update(slot, t, base, m)?
                    .ok_or_else(|| format!("invalid VecDeque {op} arguments"))
            }
        }
        Ok(append(code, Expr::void()))
    }
}
