//! Iterating string edits. Each scalar is inspected exactly once by
//! retain. A dropped drain removes the full range even if its consumer
//! stops at the first character.
use super::*;
use iterators::Local;
impl Scope<'_> {
    pub(super) fn retain_text(&mut self, slot: u32, filter: &E, limit: Option<u32>) -> Res<Expr> {
        let mut code = vec![];
        let source = self.save(slice(self.get(slot))?, &mut code);
        let n = self.save(arrays::len(&source), &mut code);
        let out = Local::new(self, owned(heap::empty(&Ty::U8)), &mut code);
        let cursor = Local::new(self, num(0), &mut code);
        let mut step = vec![];
        let (ch, end) = text::decode(self, &source, cursor.get(), &mut step);
        self.loaned.insert(slot);
        let keep =
            self.callback_with_setup(filter, vec![ch], &[0], Some(&Ty::Bool), Some(&mut code));
        self.loaned.remove(&slot);
        let item = slices::raw(&source, cursor.get(), end.clone());
        step.extend(out.set(select(keep?, join(out.get(), item), out.get())));
        step.extend(cursor.set(end));
        step.extend(Expr::void().code);
        let test = compare("<", cursor.get(), n);
        let body = expr::bounded(test.code, step, limit)?;
        code.extend(control::scoped(body));
        code.push(Step::Drop);
        assign(&mut code, slot, out.get());
        Ok(prefix(code, Expr::void()))
    }

    pub(in super::super) fn text_drain_source(&self, m: &syn::ExprMethodCall) -> bool {
        m.method == "drain"
            && path(borrows::strip(&m.receiver))
                .ok()
                .and_then(|n| self.names.get(&n))
                .is_some_and(|(slot, _)| self.locals[*slot as usize] == Ty::OwnedText)
    }

    pub(in super::super) fn drain_text(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        let slot = self.writable(&m.receiver)?;
        count("drain", m.args.len(), 1)?;
        let E::Range(r) = borrows::strip(&m.args[0]) else {
            return Err("String::drain expects a byte range".into());
        };
        let mut code = vec![];
        let data = self.save(slice(self.get(slot))?, &mut code);
        let n = arrays::len(&data);
        let b = self.text_bounds(&data, &n, r, &mut code)?;
        require(&mut code, b.valid);
        let (a, b) = (self.get(b.start), self.get(b.end));
        let removed = owned(slices::raw(&data, a.clone(), b.clone()));
        let new = self.replace_slice(&data, a, b, heap::empty(&Ty::U8));
        assign(&mut code, slot, owned(new));
        self.write_back(slot, &mut code);
        Ok(prefix(code, removed))
    }

    pub(in super::super) fn collect_drained_text(
        &self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<bool> {
        count("collect", m.args.len(), 0)?;
        if let Some(args) = &m.turbofish {
            let [syn::GenericArgument::Type(t)] = args.args.iter().collect::<Vec<_>>().as_slice()
            else {
                return Err("String drain collect needs one destination type".into());
            };
            if !matches!(t, syn::Type::Infer(_)) {
                return Ok(self.local_type(t)? == Ty::OwnedText);
            }
        }
        Ok(hint == Some(&Ty::OwnedText))
    }

    pub(in super::super) fn leak_text(
        &mut self,
        m: &syn::ExprMethodCall,
    ) -> Res<(borrows::Place, Expr)> {
        count("String::leak", m.args.len(), 0)?;
        let mut code = vec![];
        let v = self.expr(&m.receiver, Some(&Ty::OwnedText))?;
        self.consume_text(&m.receiver)?;
        let owner = self.locals.len() as u32;
        let value = self.save(v, &mut code);
        let lo = self.save_position(num(0), &mut code);
        let hi = self.save_position(arrays::len(&slice(value.clone())?), &mut code);
        Ok((
            borrows::Place::window(owner, lo, hi),
            prefix(code, view(value)),
        ))
    }
}
