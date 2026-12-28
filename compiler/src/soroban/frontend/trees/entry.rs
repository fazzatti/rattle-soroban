//! Non-escaping Entry chains and get_mut bind one saved, typed key to the
//! owning local. Writeback uses that same key even if its source changes.
use super::*;
use borrows::Place;
mod handles;
pub(in crate::soroban::frontend) use handles::Handle;
use handles::Opening;
use syn::ExprMethodCall as Call;

struct Entry {
    slot: u32,
    key: u32,
    current: Expr,
    code: Code,
}

impl Entry {
    fn borrow(self) -> (Place, Expr) {
        (
            Place::tree(self.slot, self.key),
            append(self.code, self.current),
        )
    }
}

fn method(e: &E) -> Option<&Call> {
    match borrows::strip(e) {
        E::MethodCall(m) if m.turbofish.is_none() => Some(m),
        _ => None,
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn tree_slot(&self, root: &E) -> Option<u32> {
        let id = path(borrows::strip(root)).ok()?;
        let slot = self.names.get(&id)?.0;
        matches!(self.locals[slot as usize], Ty::HeapMap(..) | Ty::HeapSet(_)).then_some(slot)
    }

    pub(in crate::soroban::frontend) fn shared_tree_item(&self, expr: &E) -> bool {
        let E::MethodCall(m) = borrows::strip(expr) else {
            return false;
        };
        let Some(slot) = self.tree_slot(&m.receiver) else {
            return false;
        };
        m.method == "get"
            || matches!(self.locals[slot as usize], Ty::HeapSet(_))
                && (m.method == "first" || m.method == "last")
    }

    pub(in crate::soroban::frontend) fn tree_mut(
        &mut self,
        slot: u32,
        m: &Call,
    ) -> Res<(Expr, views::View)> {
        count("get_mut", m.args.len(), 1)?;
        let mut code = vec![];
        let v = self.get(slot);
        let input = self.tree_ref(&m.args[0], parts(&v.ty).0)?;
        let k = self.save_position(input, &mut code);
        let choice = checked(has(&v, self.get(k)), value(&v, self.get(k)));
        Ok((append(code, choice), views::View::Tree(slot, k)))
    }

    // Collect the chain outside-in, apply and_modify callbacks inside-out.
    // A key expression can itself have effects, so never splice it twice.
    fn entry_chain(&mut self, m: &Call) -> Res<Option<Entry>> {
        if self.spec || m.turbofish.is_some() {
            return Ok(None);
        }
        let op = m.method.to_string();
        let mut edits = vec![];
        if op == "and_modify" {
            edits.push(m);
        }
        let mut root = &*m.receiver;
        while let Some(edit) = method(root).filter(|e| e.method == "and_modify") {
            edits.push(edit);
            root = &edit.receiver;
        }
        let Some(Opening {
            slot,
            key,
            infer,
            mut code,
        }) = self.begin_entry(root, op != "key" || !edits.is_empty())?
        else {
            return Ok(None);
        };
        let base = self.get(slot);
        let t = parts(&base.ty).1.unwrap();
        for edit in &edits {
            count("and_modify", edit.args.len(), 1)?;
        }
        count(
            &op,
            m.args.len(),
            usize::from(!matches!(op.as_str(), "or_default" | "key")),
        )?;
        let fresh = self.loaned.insert(slot);
        let found = has(&base, self.get(key));
        let found =
            if !edits.is_empty() && !matches!(op.as_str(), "key" | "and_modify" | "insert_entry") {
                self.save(found, &mut code)
            } else {
                found
            };
        let mut occupied = vec![];
        let current = self.save_position(value(&base, self.get(key)), &mut occupied);
        if !infer {
            for edit in edits.iter().rev() {
                let update = self.mutable_callback(
                    &edit.args[0],
                    self.get(current),
                    Place::whole(current),
                    Some(&Ty::Void),
                )?;
                occupied.extend(update.code);
                occupied.push(Step::Drop);
            }
        }
        let mut commit = vec![];
        assign(
            &mut commit,
            slot,
            put(&base, self.get(key), self.get(current)),
        );
        if !edits.is_empty() {
            // An eager argument of or_insert follows every and_modify.
            occupied.extend(commit.clone());
            occupied.extend(Expr::void().code);
            code.extend(found.code.clone());
            code.push(Step::If(occupied, Expr::void().code));
            code.push(Step::Drop);
            occupied = vec![];
        }
        if matches!(op.as_str(), "key" | "and_modify") {
            if fresh {
                self.loaned.remove(&slot);
            }
            self.write_back(slot, &mut code);
            return Ok(Some(Entry {
                slot,
                key,
                current: self.get(key),
                code,
            }));
        }
        let hint = (!infer).then_some(t);
        let fallback = match op.as_str() {
            "or_default" if infer => return Err("or_default needs the map's value type".into()),
            "or_default" => self.defs.default_value(t)?,
            "or_insert" | "insert_entry" => {
                let arg = self.expr(&m.args[0], hint)?;
                self.save(arg, &mut code)
            }
            // Both lazy entry terminals evaluate the closure on vacancy.
            // Only or_insert_with_key passes a reference to the saved key.
            _ => {
                let with_key = op == "or_insert_with_key";
                let args = with_key.then(|| self.get(key)).into_iter().collect();
                self.callback(&m.args[0], args, with_key, hint)?
            }
        };
        if fresh {
            self.loaned.remove(&slot);
        }
        if infer {
            let inferred = Ty::HeapMap(Box::new(self.get(key).ty), Box::new(fallback.ty));
            self.inference.constrain(&base, &inferred);
            return Err("give the map concrete type arguments".into());
        }
        let mut vacant = vec![];
        assign(&mut vacant, current, fallback);
        vacant.extend(commit);
        if op == "insert_entry" {
            code.extend(vacant);
        } else {
            occupied.extend(Expr::void().code);
            vacant.extend(Expr::void().code);
            code.extend(found.code);
            code.push(Step::If(occupied, vacant));
            code.push(Step::Drop);
        }
        self.write_back(slot, &mut code);
        Ok(Some(Entry {
            slot,
            key,
            current: self.get(current),
            code,
        }))
    }

    fn edge_map(&self, m: &Call) -> Res<Option<u32>> {
        if !matches!(m.method.to_string().as_str(), "first_entry" | "last_entry") {
            return Ok(None);
        }
        let Some(slot) = self.tree_slot(&m.receiver) else {
            return Ok(None);
        };
        if !matches!(self.locals[slot as usize], Ty::HeapMap(..)) {
            return Ok(None);
        }
        count(&m.method.to_string(), m.args.len(), 0)?;
        self.writable(&m.receiver)?;
        Ok(Some(slot))
    }

    fn occupied(&mut self, input: &E, op: &str) -> Res<Option<Entry>> {
        if let Some(entry) = self.held_occupied(input, op)? {
            return Ok(Some(entry));
        }
        let Some(take) = method(input) else {
            return Ok(None);
        };
        if take.method == "insert_entry" {
            if let Some(entry) = self.vacant_write(take)? {
                return Ok(Some(entry));
            }
            return self.entry_chain(take);
        }
        if take.method != "unwrap" && take.method != "expect" {
            return Ok(None);
        }
        let Some(Opening {
            slot, key, code, ..
        }) = self.open_endpoint(&take.receiver, true)?
        else {
            return Ok(None);
        };
        count(
            &take.method.to_string(),
            take.args.len(),
            usize::from(take.method == "expect"),
        )?;
        if let Some(msg) = take.args.first() {
            combinators::explicit_message(msg)?;
        }
        let base = self.get(slot);
        Ok(Some(Entry {
            slot,
            key,
            current: value(&base, self.get(key)),
            code,
        }))
    }

    pub(in crate::soroban::frontend) fn tree_entry(
        &mut self,
        m: &Call,
    ) -> Res<Option<(Place, Expr)>> {
        if self.spec || m.turbofish.is_some() {
            return Ok(None);
        }
        let entry = if m.method == "get_mut" || m.method == "into_mut" {
            let Some(entry) = self.occupied(&m.receiver, &m.method.to_string())? else {
                return Ok(None);
            };
            count(&m.method.to_string(), m.args.len(), 0)?;
            if m.method == "get_mut" {
                if let Some((slot, _)) = self.stored_entry(&m.receiver) {
                    let place = Place::entry(slot, entry.slot, entry.key);
                    return Ok(Some((place, append(entry.code, entry.current))));
                }
            }
            entry
        } else if m.method == "insert" {
            return Ok(self.vacant_write(m)?.map(Entry::borrow));
        } else {
            let Some(entry) = self.entry_chain(m)? else {
                return Ok(None);
            };
            entry
        };
        Ok(Some(entry.borrow()))
    }

    pub(in crate::soroban::frontend) fn discard_entry(&mut self, m: &Call) -> Res<Option<Expr>> {
        if m.method == "insert_entry" && m.turbofish.is_none() {
            if let Some(e) = self.vacant_write(m)? {
                return Ok(Some(append(e.code, Expr::void())));
            }
        }
        Ok(self.entry_chain(m)?.map(|e| append(e.code, Expr::void())))
    }

    pub(in crate::soroban::frontend) fn entry_method(&mut self, m: &Call) -> Res<Option<Expr>> {
        if self.spec || m.turbofish.is_some() {
            return Ok(None);
        }
        let op = m.method.to_string();
        match op.as_str() {
            "get_mut" | "into_mut" | "or_insert" | "or_insert_with" | "or_insert_with_key"
            | "or_default" => {
                return Ok(self.tree_entry(m)?.map(|(_, value)| value));
            }
            "is_some" | "is_none" => {
                let Some(slot) = self.endpoint_slot(&m.receiver)? else {
                    return Ok(None);
                };
                count(&op, m.args.len(), 0)?;
                return Ok(Some(compare(
                    if op == "is_some" { ">" } else { "==" },
                    len(&self.get(slot)),
                    num(0),
                )));
            }
            "into_key" => return self.vacant_key(m),
            "key" => {
                if let Some(key) = self.vacant_key(m)? {
                    return Ok(Some(key));
                }
                if let Some(e) = self.entry_chain(m)? {
                    return Ok(Some(append(e.code, self.get(e.key))));
                }
            }
            "insert" => {
                if let Some((_, v)) = self.tree_entry(m)? {
                    return Ok(Some(v));
                }
            }
            "get" | "remove" | "remove_entry" => {}
            _ => return Ok(None),
        }
        let Some(Entry {
            slot,
            key,
            current,
            mut code,
        }) = self.occupied(&m.receiver, &op)?
        else {
            return Ok(None);
        };
        count(&op, m.args.len(), usize::from(op == "insert"))?;
        let base = self.get(slot);
        let key = self.get(key);
        let result = match op.as_str() {
            "key" => key,
            "get" => current,
            _ => {
                let old = self.save(current, &mut code);
                let next = if op == "insert" {
                    let fresh = self.loaned.insert(slot);
                    let value = self.expr(&m.args[0], Some(&old.ty))?;
                    if fresh {
                        self.loaned.remove(&slot);
                    }
                    put(&base, key.clone(), value)
                } else {
                    remove(&base, key.clone())
                };
                assign(&mut code, slot, next);
                self.write_back(slot, &mut code);
                if op == "remove_entry" {
                    pack(key, old)
                } else {
                    old
                }
            }
        };
        Ok(Some(append(code, result)))
    }

    pub(in crate::soroban::frontend) fn entry_reference(&self, m: &Call) -> bool {
        if m.method != "get" && m.method != "key" {
            return false;
        }
        if self.stored_entry(&m.receiver).is_some() {
            return true;
        }
        let Some(source) = method(&m.receiver) else {
            return false;
        };
        let mut current = source;
        while matches!(
            current.method.to_string().as_str(),
            "unwrap" | "expect" | "insert_entry" | "and_modify"
        ) {
            let Some(inner) = method(&current.receiver) else {
                return self.stored_entry(&current.receiver).is_some();
            };
            current = inner;
        }
        matches!(
            current.method.to_string().as_str(),
            "first_entry" | "last_entry" | "entry"
        ) && self.tree_slot(&current.receiver).is_some()
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn borrowed_tree_pair(&self, expr: &E) -> bool {
        let Some(take) = method(expr) else {
            return false;
        };
        if take.method != "unwrap" && take.method != "expect" {
            return false;
        }
        let Some(source) = method(&take.receiver) else {
            return false;
        };
        matches!(
            source.method.to_string().as_str(),
            "get_key_value" | "first_key_value" | "last_key_value"
        ) && self
            .tree_slot(&source.receiver)
            .is_some_and(|i| matches!(self.locals[i as usize], Ty::HeapMap(..)))
    }
}
