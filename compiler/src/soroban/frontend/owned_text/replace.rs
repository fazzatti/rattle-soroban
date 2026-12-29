//! Owning operations on both str and String. A failed substring probe
//! may land on a continuation byte. Only cut the input at a successful
//! match or the last boundary of the text.
use super::*;
use iterators::Local;
use text::search::Pattern;

fn both(a: Expr, b: Expr) -> Expr {
    select(a, b, Expr::literal(Ty::Bool, 0))
}

impl Scope<'_> {
    pub(in super::super) fn allocate_text(
        &mut self,
        v: Expr,
        id: &str,
        args: Args,
        bound: Option<u32>,
    ) -> Res<Expr> {
        let mut code = vec![];
        let data = self.save(slice(v)?, &mut code);
        if id == "repeat" {
            count(id, args.len(), 1)?;
            let times = self.expr(args[0], Some(&Ty::U32))?;
            return self.repeat_text(data, times, code);
        }
        count(id, args.len(), if id == "replace" { 2 } else { 3 })?;
        let search = Pattern::new(self, args[0], &mut code)?;
        let replacement = self.string_rhs(args[1])?;
        let replacement = self.save(replacement, &mut code);
        let count = match args.get(2) {
            Some(n) => self.expr(n, Some(&Ty::U32))?,
            None => num(u32::MAX),
        };
        let left = Local::new(self, count, &mut code);
        let len = self.save(arrays::len(&data), &mut code);
        let cursor = Local::new(self, num(0), &mut code);
        let previous = Local::new(self, num(0), &mut code);
        let out = Local::new(self, owned(heap::empty(&Ty::U8)), &mut code);
        let more = || compare(">", left.get(), num(0));
        let guard = both(compare("<", cursor.get(), len.clone()), more());
        let mut step = vec![];
        let hit = search.probe(self, &data, cursor.get(), &len, false, &mut step)?;
        let matched = self.save(hit.matched, &mut step);
        let leading = slices::raw(&data, previous.get(), cursor.get());
        let changed = join(join(out.get(), leading), replacement.clone());
        step.extend(out.set(select(matched.clone(), changed, out.get())));
        step.extend(previous.set(select(matched.clone(), hit.edge, previous.get())));
        step.extend(left.set(select(
            matched.clone(),
            calc("-", left.get(), num(1)),
            left.get(),
        )));
        let advance = select(matched, previous.get(), hit.next.clone());
        step.extend(cursor.set(select(search.empty(), hit.next, advance)));
        step.extend(Expr::void().code);
        let cap = data.ty.sequence().unwrap().1;
        let limit = bound.or((cap <= 64).then_some(cap));
        let body = expr::bounded(guard.code, step, limit)?;
        code.extend(control::scoped(body));
        code.push(Step::Drop);
        let tail = slices::raw(&data, previous.get(), len);
        let finish = self.save(join(out.get(), tail), &mut code);
        // Empty patterns have a final zero-width match at len, even
        // when the original string is empty.
        let extra = both(search.empty(), more());
        Ok(prefix(
            code,
            select(extra, join(finish.clone(), replacement), finish),
        ))
    }

    fn repeat_text(&mut self, data: Expr, times: Expr, mut code: Code) -> Res<Expr> {
        // Double the fragment after consuming each low bit of the count.
        // The bound depends on the guest usize width, not the output size.
        let bits = match times.code.as_slice() {
            [Step::Call(Call {
                op: Op::Literal(s), ..
            })] => 32 - s.parse::<u32>().unwrap().leading_zeros(),
            _ => 32,
        };
        let left = Local::new(self, times, &mut code);
        let chunk = Local::new(self, owned(data.clone()), &mut code);
        let out = Local::new(self, owned(heap::empty(&Ty::U8)), &mut code);
        let more = compare("!=", left.get(), num(0));
        let fits = compare(
            "<=",
            arrays::len(&data),
            calc("/", num(i32::MAX as u32), left.get()),
        );
        require(
            &mut code,
            select(more.clone(), fits, Expr::literal(Ty::Bool, 1)),
        );
        let odd = compare("!=", calc("&", left.get(), num(1)), num(0));
        let mut body = out.set(select(odd, join(out.get(), chunk.get()), out.get()));
        body.extend(left.set(calc(">>", left.get(), num(1))));
        body.extend(chunk.set(select(
            more.clone(),
            join(chunk.get(), chunk.get()),
            chunk.get(),
        )));
        body.extend(Expr::void().code);
        code.extend(expr::bounded(more.code, body, Some(bits))?);
        code.push(Step::Drop);
        Ok(prefix(code, out.get()))
    }
}
