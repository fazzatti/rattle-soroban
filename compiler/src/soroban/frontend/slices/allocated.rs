//! Owning slice methods. Results have their own Rust allocation history
//! even when a persistent host object can be shared with the input.
use super::*;
use iterators::Local;
use pattern::append;
use syn::ExprMethodCall as Call;

// The repeat loop shifts the remaining count right once per doubling.
// Infer an upper bound from typed u32 operations only. In particular,
// casting a negative signed remainder to usize is not a small count.
fn repeat_bound(mut code: &[Step]) -> Option<u32> {
    let mut extra = 0u32;
    loop {
        let (Step::Call(last), before) = code.split_last()? else {
            return None;
        };
        if last.ret != Ty::U32 {
            return None;
        }
        match &last.op {
            Op::Literal(value) if last.args.is_empty() => {
                return extra.checked_add(value.parse().ok()?)
            }
            Op::IntCast | Op::Convert if last.args == [Ty::U32] => code = before,
            Op::Arithmetic(op) if last.args == [Ty::U32, Ty::U32] => {
                let (Step::Call(rhs), left) = before.split_last()? else {
                    return None;
                };
                let Op::Literal(value) = &rhs.op else {
                    return None;
                };
                if rhs.ret != Ty::U32 || !rhs.args.is_empty() || left.is_empty() {
                    return None;
                }
                let k = value.parse::<u32>().ok()?;
                match op.as_str() {
                    "%" => return extra.checked_add(k.checked_sub(1)?),
                    "&" => return extra.checked_add(k),
                    "+" => {
                        extra = extra.checked_add(k)?;
                        code = left;
                    }
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
}

fn concatenate(left: Expr, right: Expr) -> Expr {
    let (op, repr) = storage(&left);
    let ty = left.ty.clone();
    host_expr(
        &format!("{op}_append"),
        vec![arrays::view(left), arrays::view(right)],
        repr,
    )
    .array_view(ty)
}

fn page_type(t: &Ty) -> Res<(Ty, bool)> {
    match t {
        Ty::Array(elem, _) | Ty::Slice(elem, _) | Ty::HeapVec(elem) => Ok((*elem.clone(), false)),
        Ty::Text(_) | Ty::OwnedText | Ty::BoxedText | Ty::CowText => Ok((Ty::U8, true)),
        _ => Err("concat and join expect rows of slices, vectors, arrays or text".into()),
    }
}

impl Scope<'_> {
    pub(in super::super) fn allocated_slice(&mut self, receiver: Expr, m: &Call) -> Res<Expr> {
        let id = m.method.to_string();
        match id.as_str() {
            "concat" | "connect" | "join" => self.join_rows(receiver, m),
            "repeat" => self.repeat_slice(receiver, m),
            _ => {
                count(&id, m.args.len(), 0)?;
                let mut code = vec![];
                let slot = self.save_position(receiver, &mut code);
                let changed = self.change_case(&self.get(slot), slot, m, &mut code)?;
                Ok(append(code, changed.array_view(heap::ty(&Ty::U8))))
            }
        }
    }

    fn join_separator(&mut self, expr: &E, elem: &Ty, strings: bool) -> Res<Expr> {
        if strings {
            let value = self.expr(expr, None)?;
            return text::data(value);
        }
        let input = borrows::strip(expr);
        let inner = match input {
            E::Reference(r) => borrows::strip(&r.expr),
            _ => input,
        };
        let hint = expr::bare(inner).then_some(elem);
        let value = self.expr(expr, hint)?;
        if self.reference_depth(expr) == 0 && !matches!(value.ty, Ty::Slice(..)) {
            return Err("join needs a borrowed separator element or slice".into());
        }
        if &value.ty == elem {
            return Ok(heap::pushed(heap::empty(elem), value));
        }
        if matches!(&value.ty, Ty::Array(t,_)|Ty::Slice(t,_)|Ty::HeapVec(t) if &**t==elem) {
            return Ok(value);
        }
        Err("join separator must match the row element type".into())
    }

    // The separator expression is evaluated once, even for zero or one
    // row. The first row has no separator. Empty interior rows still do.
    fn join_rows(&mut self, receiver: Expr, m: &Call) -> Res<Expr> {
        let id = m.method.to_string();
        count(&id, m.args.len(), usize::from(id != "concat"))?;
        let (row, cap) = receiver.ty.sequence().unwrap();
        let (elem, strings) = page_type(row)?;
        let mut code = vec![];
        let pages = self.save(receiver, &mut code);
        let sep = if let Some(e) = m.args.first() {
            let v = self.join_separator(e, &elem, strings)?;
            Some(self.save(v, &mut code))
        } else {
            None
        };
        let size = self.save(len(&pages), &mut code);
        let output = Local::new(self, heap::empty(&elem), &mut code);
        let cursor = Local::new(self, num(0), &mut code);
        let page = item(pages, cursor.get());
        let page = if strings { text::data(page)? } else { page };
        let mut body = vec![];
        if let Some(separator) = sep {
            let combined = concatenate(output.get(), separator);
            body.extend(output.set(select(
                compare(">", cursor.get(), num(0)),
                combined,
                output.get(),
            )));
        }
        body.extend(output.set(concatenate(output.get(), page)));
        body.extend(cursor.set(calc("+", cursor.get(), num(1))));
        body.extend(Expr::void().code);
        let limit = expr::loop_bound(&m.attrs)?.or((cap <= 64).then_some(cap));
        let more = compare("<", cursor.get(), size);
        code.extend(expr::bounded(more.code, body, limit)?);
        code.push(Step::Drop);
        let result = if strings {
            output.get().array_view(Ty::OwnedText)
        } else {
            output.get()
        };
        Ok(append(code, result))
    }

    fn repeat_slice(&mut self, receiver: Expr, m: &Call) -> Res<Expr> {
        count("repeat", m.args.len(), 1)?;
        let (elem, _) = receiver.ty.sequence().unwrap();
        let size = position::stride(elem)
            .map_err(|_| "slice repeat needs a Copy element with known wasm32 layout")?;
        let max = (i32::MAX as u32).checked_div(size).unwrap_or(u32::MAX);
        let target = heap::ty(elem);
        let mut code = vec![];
        let data = self.save(receiver.array_view(target), &mut code);
        let n = self.expr(&m.args[0], Some(&Ty::U32))?;
        let passes = unsigned(&m.args[0])
            .ok()
            .or_else(|| repeat_bound(&n.code))
            .map_or(31, |n| n.max(1).ilog2());
        let n = self.save(n, &mut code);
        let width = self.save(len(&data), &mut code);
        let nonempty = compare(">", n.clone(), num(0));
        let fits = compare("<=", width.clone(), calc("/", num(max), n.clone()));
        require(&mut code, select(nonempty.clone(), fits, flag(true)));
        // Build the largest power-of-two prefix, then append one final
        // prefix of that initialized buffer. No intermediate exceeds the
        // requested length. On wasm32 at most 31 doublings are possible.
        let mut work = vec![];
        let output = Local::new(self, data.clone(), &mut work);
        let rest = Local::new(self, n.clone(), &mut work);
        let mut body = output.set(concatenate(output.get(), output.get()));
        body.extend(rest.set(calc(">>", rest.get(), num(1))));
        body.extend(Expr::void().code);
        let more = compare(">", rest.get(), num(1));
        work.extend(expr::bounded(more.code, body, Some(passes))?);
        work.push(Step::Drop);
        let missing = self.save(
            calc("-", calc("*", width, n), len(&output.get())),
            &mut work,
        );
        let final_part = raw(&output.get(), num(0), missing.clone()).array_view(data.ty.clone());
        let complete = select(
            compare("==", missing, num(0)),
            output.get(),
            concatenate(output.get(), final_part),
        );
        let empty = raw(&data, num(0), num(0)).array_view(data.ty);
        Ok(append(
            code,
            select(nonempty, append(work, complete), empty),
        ))
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/repeat_bound.rs"]
mod tests;
