//! A failed conditional pull leaves exactly one value in the buffer.
//! next_if_map can supply a replacement, while next_if_map_mut retains
//! writes made through the borrowed item, even on a rejected pull.
use super::*;

impl Cursor {
    pub(in super::super) fn available(&self, scope: &Scope<'_>) -> Res<()> {
        if scope.loaned.contains(&self.pull.slot) {
            return Err("finish borrowing the peeked value before using this iterator".into());
        }
        Ok(())
    }

    fn conditional(
        &self,
        scope: &mut Scope<'_>,
        m: &MethodCall,
        hint: Option<&Ty>,
        init: &mut Code,
    ) -> Res<Expr> {
        let name = m.method.to_string();
        let id = name.as_str();
        count(id, m.args.len(), 1)?;
        let arg = &m.args[0];
        let value = self.pull.value.clone();
        let item = &value.ty;
        let depth = self.pull.depth;
        let kind = matches!(id, "next_if_map" | "next_if_map_mut");
        let output = if let Some(g) = &m.turbofish {
            match g.args.iter().collect::<Vec<_>>().as_slice() {
                [syn::GenericArgument::Type(t)] if kind || id == "next_if_eq" => {
                    Some(scope.local_type(t)?)
                }
                _ => return Err(format!("unexpected type arguments for {id}")),
            }
        } else if kind {
            match hint {
                Some(Ty::Option(t) | Ty::LocalOption(t)) => Some((**t).clone()),
                _ => None,
            }
        } else {
            None
        };
        // Evaluate the comparison target or closure captures before
        // calling the source. Run the callback only when an item exists.
        let mut test = vec![];
        let mut reject = vec![];
        let (accept, mapped) = match id {
            "next_if_eq" => {
                if scope.reference_depth(arg) == 0 {
                    return Err("next_if_eq expects a shared reference".into());
                }
                let rhs = scope.expr(arg, Some(output.as_ref().unwrap_or(item)))?;
                let rhs = scope.save(rhs, init);
                (scope.arithmetic("==", value.clone(), rhs)?, value)
            }
            "next_if" => {
                let ok = scope.inline(
                    arg,
                    vec![value.clone()],
                    &[depth + 1],
                    Some(&Ty::Bool),
                    Some(init),
                    None,
                )?;
                (ok.expect(&Ty::Bool)?, value)
            }
            _ => {
                let mutable = id == "next_if_map_mut";
                if mutable && depth > 0 {
                    return Err(
                        "copy the iterator items before borrowing a peeked value mutably".into(),
                    );
                }
                let expected = output.map(|t| t.outcome((!mutable).then_some(item), scope.defs));
                let place = mutable.then(|| borrows::Place::whole(self.pull.slot));
                let v = scope.inline(
                    arg,
                    vec![value.clone()],
                    &[depth + usize::from(mutable)],
                    expected.as_ref(),
                    Some(init),
                    place,
                )?;
                let result = scope.save(v, &mut test);
                let Some((out, error)) = outcomes::parts(&result.ty) else {
                    return Err(format!(
                        "{id} must return {}",
                        if mutable { "an Option" } else { "a Result" }
                    ));
                };
                if error != (!mutable).then_some(item) {
                    return Err(format!(
                        "{id} must return {}",
                        if mutable {
                            "an Option"
                        } else {
                            "a Result with the iterator item as its error"
                        }
                    ));
                }
                if !mutable {
                    slices::assign(&mut reject, self.pull.slot, outcomes::error(&result, item));
                }
                (outcomes::present(&result), outcomes::get(&result, out))
            }
        };
        let empty = terminal::none(&mapped.ty, scope.defs)?;
        let mut consume = self.buffered.as_ref().unwrap().set(flag(false));
        if let Some(n) = &self.remaining {
            consume.extend(n.change("-"));
        }
        let yes = pattern::append(consume, terminal::some(mapped));
        let no = pattern::append(reject, empty.clone());
        let decision = pattern::append(test, select(accept, yes, no));
        Ok(select(self.fill(), decision, empty))
    }
}

impl Scope<'_> {
    fn preview(&mut self, m: &MethodCall, init: &mut Code) -> Res<Option<Rc<Cursor>>> {
        let Some(pipe) = Pipeline::parse(self, &m.receiver) else {
            return Ok(None);
        };
        if !pipe.peekable(self) {
            return Err(format!("{} needs a peekable iterator", m.method));
        }
        let limit = loop_bound(&m.attrs)?;
        let cursor = if pipe.adapters.is_empty() {
            named(self, pipe.source).unwrap()
        } else {
            let walk = pipe.start(self, limit, false, None)?;
            Rc::new(Cursor::capture(self, walk, true, init)?)
        };
        cursor.available(self)?;
        Ok(Some(cursor))
    }

    pub(in crate::soroban::frontend) fn peek_view(
        &mut self,
        m: &MethodCall,
    ) -> Res<Option<(Expr, views::View)>> {
        let mut init = vec![];
        let Some(c) = self.preview(m, &mut init)? else {
            return Ok(None);
        };
        count("peek_mut", m.args.len(), 0)?;
        if c.pull.depth > 0 {
            return Err("copy the iterator items before borrowing a peeked value mutably".into());
        }
        let value = pattern::append(init, c.peek());
        Ok(Some((value, views::View::Buffered(c.pull.slot))))
    }

    pub(in super::super) fn conditional_pull(
        &mut self,
        m: &MethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let mut init = vec![];
        let Some(c) = self.preview(m, &mut init)? else {
            return Ok(None);
        };
        self.loaned.insert(c.pull.slot);
        let output = c.conditional(self, m, hint, &mut init);
        self.loaned.remove(&c.pull.slot);
        Ok(Some(pattern::append(init, output?)))
    }
}
