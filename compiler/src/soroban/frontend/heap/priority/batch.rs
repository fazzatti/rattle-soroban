//! Bulk operations must restore heap order from the first changed
//! position, preserving the original prefix as Rust does.
use super::*;

impl Scope<'_> {
    pub(super) fn priority_batch(&mut self, slot: u32, t: &Ty, m: &Call) -> Res<Expr> {
        let op = m.method.to_string();
        count(&op, m.args.len(), 1)?;
        let base = self.get(slot);
        let limit = expr::loop_bound(&m.attrs)?;
        let mut code = vec![];
        let n = self.save(len(&base), &mut code);
        let start = match op.as_str() {
            "retain" => {
                let first = self.save_position(n, &mut code);
                code.extend(
                    self.filter_elements(slot, t, m, None, limit, Some(first))?
                        .code,
                );
                code.push(Step::Drop);
                self.get(first)
            }
            "extend" => {
                self.check_extension(slot, &m.args[0])?;
                code.extend(self.extend_heap(slot, &m.args[0], limit, true)?.code);
                code.push(Step::Drop);
                self.grow_capacity(slot, &mut code)?;
                n
            }
            _ => {
                let (other, source) = self.mutable_place(&m.args[0])?;
                if other.slot == slot {
                    return Err("append needs distinct BinaryHeap owners".into());
                }
                self.inference.constrain(&base, &source.ty);
                self.inference.constrain(&source, &base.ty);
                let source = self.save(source.expect(&base.ty)?, &mut code);
                let b = self.save(len(&source), &mut code);
                let swap = self.save(compare("<", n.clone(), b.clone()), &mut code);
                // Rust appends the smaller allocation to the larger one.
                let saved = self.save_position(base.clone(), &mut code);
                self.snapshot_capacity(slot, saved, &mut code);
                let mut branch = vec![];
                self.swap_capacity(slot, other.slot, saved, &mut branch)?;
                if !branch.is_empty() {
                    code.extend(
                        select(swap.clone(), append(branch, Expr::void()), Expr::void()).code,
                    );
                    code.push(Step::Drop);
                }
                other.store(self, empty(t).array_view(base.ty.clone()), &mut code);
                let (prefix, repr) = storage(&base);
                let join = |first, second| {
                    host_expr(
                        &format!("{prefix}_append"),
                        vec![view(first), view(second)],
                        repr.clone(),
                    )
                    .array_view(base.ty.clone())
                };
                let result = select(
                    swap,
                    join(source.clone(), base.clone()),
                    join(base.clone(), source),
                );
                assign(&mut code, slot, result);
                self.grow_capacity(slot, &mut code)?;
                calc("max", n, b)
            }
        };
        order::comparable(t)?;
        self.rebuild_tail(slot, start, limit, &mut code)?;
        Ok(append(code, Expr::void()))
    }

    // A PeekMut guard borrows the original root until it is released.
    // Rebuilding from the same saved heap on each write preserves the
    // identity of the borrowed item even if its first write demotes it.
    pub(in crate::soroban::frontend) fn priority_peek(
        &mut self,
        m: &Call,
    ) -> Res<Option<(Expr, views::View)>> {
        let Some(slot) = self.priority_slot(&m.receiver) else {
            return Ok(None);
        };
        self.writable(&m.receiver)?;
        count("peek_mut", m.args.len(), 0)?;
        let mut code = vec![];
        let original = self.save(self.get(slot), &mut code);
        let t = original.ty.sequence_storage().unwrap().0;
        order::comparable(t)?;
        let n = self.save(len(&original), &mut code);
        let current = self.locals.len() as u32;
        self.locals.push(t.clone());
        let mut repair = vec![];
        assign(&mut repair, slot, original.clone());
        self.sift_down(
            slot,
            num(0),
            n.clone(),
            self.get(current),
            None,
            &mut repair,
        )?;
        self.heap_repairs.insert(
            current,
            Guard {
                repair,
                original: original.clone(),
                depth: self.control.len(),
                taken: false,
            },
        );
        let out = slices::checked(compare(">", n, num(0)), item(original, num(0)));
        Ok(Some((
            append(code, out),
            views::View::Priority(slot, current),
        )))
    }
}
