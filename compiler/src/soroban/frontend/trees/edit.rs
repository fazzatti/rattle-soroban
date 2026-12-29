//! Compute return values against the old map, then write a replacement
//! map into the mutable binding. Deleting an absent key is a no-op.
use super::*;
use mutation::Use;

enum Batch {
    Append,
    Extend,
    Split,
    Retain,
}

enum Update {
    Insert,
    Remove,
    Pop(bool),
    Clear,
    Batch(Batch),
}

impl Update {
    // Receiver dispatch and lowering must accept exactly the same methods.
    fn classify(ty: &Ty, op: &str) -> Option<Self> {
        let (_, item) = ty.tree_parts()?;
        Some(match op {
            "insert" => Self::Insert,
            "replace" if item.is_none() => Self::Insert,
            "remove" => Self::Remove,
            "take" if item.is_none() => Self::Remove,
            "remove_entry" if item.is_some() => Self::Remove,
            "pop_first" | "pop_last" => Self::Pop(op == "pop_last"),
            "clear" => Self::Clear,
            "append" => Self::Batch(Batch::Append),
            "extend" => Self::Batch(Batch::Extend),
            "split_off" => Self::Batch(Batch::Split),
            "retain" => Self::Batch(Batch::Retain),
            _ => return None,
        })
    }
}

pub(in crate::soroban::frontend) fn updates(ty: &Ty, op: &str) -> bool {
    Update::classify(ty, op).is_some()
}

impl Scope<'_> {
    fn insert_tree(&mut self, slot: u32, m: &syn::ExprMethodCall, usage: Use) -> Res<Expr> {
        let mut code = vec![];
        let base = self.get(slot);
        let (key, item) = parts(&base.ty);
        count(
            &m.method.to_string(),
            m.args.len(),
            1 + usize::from(item.is_some()),
        )?;
        let infer = self.undecided(&m.receiver);
        let k = self.expr(&m.args[0], (!infer).then_some(key))?;
        let k = self.save(k, &mut code);
        let v = if let Some(t) = item {
            let value = self.expr(&m.args[1], (!infer).then_some(t))?;
            self.save(value, &mut code)
        } else {
            flag(true)
        };
        if infer {
            let key = Box::new(k.ty);
            let ty = if item.is_some() {
                Ty::HeapMap(key, Box::new(v.ty))
            } else {
                Ty::HeapSet(key)
            };
            self.inference.constrain(&base, &ty);
            return Err("give the ordered collection concrete type arguments".into());
        }
        let result = if matches!(usage, Use::Statement) {
            Expr::void()
        } else {
            let found = has(&base, k.clone());
            let old = if item.is_none() && m.method == "insert" {
                compare("==", found, flag(false))
            } else {
                checked(found, value(&base, k.clone()))
            };
            self.save(old, &mut code)
        };
        assign(&mut code, slot, put(&base, k, v));
        Ok(append(code, result))
    }

    fn remove_tree(&mut self, slot: u32, m: &syn::ExprMethodCall, usage: Use) -> Res<Expr> {
        let mut code = vec![];
        let base = self.get(slot);
        count(&m.method.to_string(), m.args.len(), 1)?;
        let (key, item) = parts(&base.ty);
        let input = self.tree_ref(&m.args[0], key)?;
        let k = self.save(input, &mut code);
        let found = self.save(has(&base, k.clone()), &mut code);
        let result = match usage {
            Use::Statement => Expr::void(),
            Use::Presence(_) if item.is_none() => {
                return Err("BTreeSet::remove returns bool".into())
            }
            Use::Presence(yes) => compare("==", found.clone(), flag(yes)),
            Use::Value if item.is_none() && m.method == "remove" => found.clone(),
            Use::Value => {
                let previous = if m.method == "remove_entry" {
                    pair(&base, k.clone())
                } else {
                    value(&base, k.clone())
                };
                self.save(checked(found.clone(), previous), &mut code)
            }
        };
        let next = select(found, remove(&base, k), base);
        assign(&mut code, slot, next);
        Ok(append(code, result))
    }

    fn pop_tree(&mut self, slot: u32, last: bool) -> Res<Expr> {
        let base = self.get(slot);
        let mut code = vec![];
        let mut body = vec![];
        let n = self.save(len(&base), &mut code);
        let key = self.save(key_at(&base, edge(n.clone(), last)), &mut body);
        let out = self.save(pair(&base, key.clone()), &mut body);
        assign(&mut body, slot, remove(&base, key));
        Ok(append(
            code,
            checked(compare(">", n, num(0)), append(body, out)),
        ))
    }

    pub(in crate::soroban::frontend) fn tree_update(
        &mut self,
        slot: u32,
        m: &syn::ExprMethodCall,
        usage: Use,
    ) -> Res<Expr> {
        let id = m.method.to_string();
        match Update::classify(&self.locals[slot as usize], &id)
            .expect("typed ordered collection update")
        {
            Update::Insert => self.insert_tree(slot, m, usage),
            Update::Remove => self.remove_tree(slot, m, usage),
            Update::Pop(last) => {
                count(&id, m.args.len(), 0)?;
                self.pop_tree(slot, last)
            }
            Update::Batch(batch) => {
                count(&id, m.args.len(), 1)?;
                let arg = &m.args[0];
                let limit = expr::loop_bound(&m.attrs)?;
                match batch {
                    Batch::Append => self.append_tree(slot, arg, limit),
                    Batch::Extend => self.extend_tree(slot, arg, limit),
                    Batch::Split => self.split_tree(slot, arg, limit),
                    Batch::Retain => self.filter_tree(slot, arg, limit, None, None),
                }
            }
            Update::Clear => {
                count(&id, m.args.len(), 0)?;
                let mut code = vec![];
                assign(&mut code, slot, empty(&self.locals[slot as usize]));
                Ok(append(code, Expr::void()))
            }
        }
    }
}
