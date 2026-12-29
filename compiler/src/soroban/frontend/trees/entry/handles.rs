//! A local Entry owns the exclusive loan and a saved key. No storage
//! location or map address escapes through the pattern's temporary payload.
use super::*;
use quote::ToTokens;
use syn::Pat;
use views::View;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Entry,
    Occupied,
    Vacant,
    Endpoint,
}

#[derive(Clone, Copy)]
pub(in crate::soroban::frontend) struct Handle {
    pub owner: u32,
    key: u32,
    kind: Kind,
    depth: usize,
    infer: bool,
    taken: bool,
}

pub(super) struct Opening {
    pub slot: u32,
    pub key: u32,
    pub infer: bool,
    pub code: Code,
}

impl Scope<'_> {
    fn attach_handle(&mut self, slot: u32, opening: &Opening, kind: Kind) {
        self.entries.insert(
            slot,
            Handle {
                owner: opening.slot,
                key: opening.key,
                kind,
                depth: self.control.len(),
                taken: false,
                infer: opening.infer,
            },
        );
        self.loaned.insert(opening.slot);
    }

    pub(in crate::soroban::frontend) fn attach_entry(
        &mut self,
        slot: u32,
        owner: u32,
        key: u32,
        vacant: bool,
    ) {
        let opening = Opening {
            slot: owner,
            key,
            infer: false,
            code: vec![],
        };
        self.attach_handle(
            slot,
            &opening,
            if vacant { Kind::Vacant } else { Kind::Occupied },
        );
    }

    pub(in crate::soroban::frontend) fn stored_entry(&self, root: &E) -> Option<(u32, Handle)> {
        let name = path(borrows::strip(root)).ok()?;
        let slot = self.names.get(&name)?.0;
        Some((slot, *self.entries.get(&slot)?))
    }

    pub(in crate::soroban::frontend) fn saved_entry_value(
        &self,
        root: &E,
        vacant_only: bool,
    ) -> Option<Ty> {
        let (_, handle) = self.stored_entry(root)?;
        if vacant_only && handle.kind != Kind::Vacant {
            return None;
        }
        parts(&self.locals[handle.owner as usize]).1.cloned()
    }

    fn held(&mut self, root: &E, kind: Kind, consume: bool, mutable: bool) -> Res<Option<Handle>> {
        let Some((slot, handle)) = self.stored_entry(root).filter(|(_, h)| h.kind == kind) else {
            return Ok(None);
        };
        if mutable {
            self.writable(root)?;
        } else {
            self.available(slot)?;
        }
        if handle.taken {
            return Err("this BTreeMap entry was already consumed".into());
        }
        if consume {
            if handle.depth != self.control.len() {
                return Err("cannot consume a captured BTreeMap entry in a loop".into());
            }
            self.entries.get_mut(&slot).unwrap().taken = true;
            // A vacant insertion must reserve the map until its eager
            // argument is evaluated. Other terminals acquire their own
            // loan before evaluating a callback or creating a reborrow.
            if kind != Kind::Vacant {
                self.loaned.remove(&handle.owner);
            }
        }
        Ok(Some(handle))
    }

    pub(super) fn begin_entry(&mut self, root: &E, consume: bool) -> Res<Option<Opening>> {
        if let Some(h) = self.held(root, Kind::Entry, consume, false)? {
            return Ok(Some(Opening {
                slot: h.owner,
                key: h.key,
                infer: h.infer,
                code: vec![],
            }));
        }
        let Some(entry) = method(root).filter(|e| e.method == "entry") else {
            return Ok(None);
        };
        let Some(slot) = self.tree_slot(&entry.receiver) else {
            return Ok(None);
        };
        let base = self.get(slot);
        let Ty::HeapMap(k, _) = &base.ty else {
            return Err("entry requires a BTreeMap".into());
        };
        self.writable(&entry.receiver)?;
        count("entry", entry.args.len(), 1)?;
        let mut code = vec![];
        let infer = self.undecided(&entry.receiver);
        let input = self.expr(&entry.args[0], (!infer).then_some(k))?;
        let key = self.save_position(input, &mut code);
        Ok(Some(Opening {
            slot,
            key,
            infer,
            code,
        }))
    }

    fn open_request(&mut self, source: &E) -> Res<Option<Opening>> {
        if let Some(edit) = method(source).filter(|m| m.method == "and_modify") {
            return Ok(self.entry_chain(edit)?.map(|e| Opening {
                slot: e.slot,
                key: e.key,
                infer: self.undecided_slot(e.slot),
                code: e.code,
            }));
        }
        self.begin_entry(source, true)
    }

    pub(super) fn endpoint_slot(&mut self, source: &E) -> Res<Option<u32>> {
        if let Some(h) = self.held(source, Kind::Endpoint, false, false)? {
            return Ok(Some(h.owner));
        }
        match method(source) {
            Some(m) => self.edge_map(m),
            None => Ok(None),
        }
    }

    // Reading an empty map's last position would underflow before
    // observing None. Compute the key only in the nonempty branch.
    pub(super) fn open_endpoint(&mut self, source: &E, required: bool) -> Res<Option<Opening>> {
        let mut code = vec![];
        if let Some(h) = self.held(source, Kind::Endpoint, true, false)? {
            if required {
                slices::require(&mut code, compare(">", len(&self.get(h.owner)), num(0)));
            }
            return Ok(Some(Opening {
                slot: h.owner,
                key: h.key,
                infer: false,
                code,
            }));
        }
        let Some(call) = method(source) else {
            return Ok(None);
        };
        let Some(slot) = self.edge_map(call)? else {
            return Ok(None);
        };
        let base = self.get(slot);
        let n = self.save(len(&base), &mut code);
        let valid = compare(">", n.clone(), num(0));
        let index = edge(n, call.method == "last_entry");
        let mut load = vec![];
        let key = self.save_position(key_at(&base, index), &mut load);
        if required {
            slices::require(&mut code, valid);
            code.extend(load);
        } else {
            code.extend(select(valid, append(load, Expr::void()), Expr::void()).code);
            code.push(Step::Drop);
        }
        Ok(Some(Opening {
            slot,
            key,
            infer: false,
            code,
        }))
    }

    pub(in crate::soroban::frontend) fn bind_entry_handle(
        &mut self,
        local: &syn::Local,
        stmts: &[syn::Stmt],
        code: &mut Code,
    ) -> Res<Option<(u32, usize)>> {
        let (Pat::Ident(id), Some(init)) = (&local.pat, &local.init) else {
            return Ok(None);
        };
        if init.diverge.is_some() || id.by_ref.is_some() || id.subpat.is_some() {
            return Ok(None);
        }
        let (opening, kind) = if let Some(open) = self.open_request(&init.expr)? {
            (open, Kind::Entry)
        } else if let Some(open) = self.open_endpoint(&init.expr, false)? {
            (open, Kind::Endpoint)
        } else if let Some(entry) = self.occupied(&init.expr, "move")? {
            (
                Opening {
                    slot: entry.slot,
                    key: entry.key,
                    infer: false,
                    code: entry.code,
                },
                Kind::Occupied,
            )
        } else {
            return Ok(None);
        };
        let name = id.ident.to_string();
        let slot = self.bind(&name, Ty::Void, id.mutability.is_some())?;
        self.attach_handle(slot, &opening, kind);
        code.extend(opening.code);
        Ok(Some((opening.slot, borrows::last_use(stmts, &name))))
    }

    pub(in crate::soroban::frontend) fn entry_scrutinee(
        &mut self,
        source: &E,
    ) -> Res<Option<(Expr, View)>> {
        if self.spec {
            return Ok(None);
        }
        let Some(Opening {
            slot,
            key,
            infer,
            code,
        }) = self.open_request(source)?
        else {
            let Some(Opening {
                slot, key, code, ..
            }) = self.open_endpoint(source, false)?
            else {
                return Ok(None);
            };
            let present = compare(">", len(&self.get(slot)), num(0));
            let result = checked(present, self.get(key));
            return Ok(Some((append(code, result), View::MapEdge(slot, key))));
        };
        if infer {
            return Err("matching an entry needs concrete map key and value types".into());
        }
        let t = self.get(key).ty;
        let status = has(&self.get(slot), self.get(key));
        let result = fallible::pair(status, self.get(key), t.clone(), t);
        Ok(Some((append(code, result), View::MapEntry(slot, key))))
    }

    pub(in crate::soroban::frontend) fn entry_pattern(
        choice: &mut Pat,
        view: View,
        alternatives: bool,
    ) -> Res<Option<(String, View, bool)>> {
        const EXPECT: &str = "expected Entry::Occupied(name) or Entry::Vacant(name)";
        let endpoint = matches!(view, View::MapEdge(..));
        let variant = match choice {
            Pat::Wild(_) => return Ok(None),
            Pat::Ident(id) if endpoint && id.ident == "None" => return Ok(None),
            Pat::Path(_) if endpoint => return Ok(None),
            Pat::TupleStruct(p) if p.elems.len() == 1 => p,
            _ => return Err(EXPECT.into()),
        };
        let path = variant.path.to_token_stream().to_string().replace(' ', "");
        let vacant = match (endpoint, path.as_str()) {
            (true, "Some" | "Option::Some") => false,
            (true, _) => return Err("expected Some(entry) or None for a map endpoint".into()),
            (false, "alloc::collections::btree_map::Entry::Occupied") => {
                variant.path = syn::parse_quote!(Ok);
                false
            }
            (false, "alloc::collections::btree_map::Entry::Vacant") => {
                variant.path = syn::parse_quote!(Err);
                true
            }
            _ => return Err(EXPECT.into()),
        };
        match &variant.elems[0] {
            Pat::Wild(_) => Ok(None),
            Pat::Ident(id) if id.by_ref.is_none() && id.subpat.is_none() && !alternatives => {
                Ok(Some((id.ident.to_string(), view, vacant)))
            }
            _ => Err("bind an entry to a single name in its own arm".into()),
        }
    }

    pub(super) fn held_occupied(&mut self, root: &E, op: &str) -> Res<Option<Entry>> {
        let consume = matches!(op, "move" | "into_mut" | "remove" | "remove_entry");
        let mutable = matches!(op, "get_mut" | "insert");
        let Some(h) = self.held(root, Kind::Occupied, consume, mutable)? else {
            return Ok(None);
        };
        let current = value(&self.get(h.owner), self.get(h.key));
        Ok(Some(Entry {
            slot: h.owner,
            key: h.key,
            current,
            code: vec![],
        }))
    }

    pub(super) fn vacant_key(&mut self, m: &Call) -> Res<Option<Expr>> {
        let Some(h) = self.held(&m.receiver, Kind::Vacant, m.method == "into_key", false)? else {
            return Ok(None);
        };
        count(&m.method.to_string(), m.args.len(), 0)?;
        if m.method == "into_key" {
            self.loaned.remove(&h.owner);
        }
        Ok(Some(self.get(h.key)))
    }

    pub(super) fn vacant_write(&mut self, m: &Call) -> Res<Option<Entry>> {
        let Some(h) = self.held(&m.receiver, Kind::Vacant, true, false)? else {
            return Ok(None);
        };
        count(&m.method.to_string(), m.args.len(), 1)?;
        let base = self.get(h.owner);
        let v = self.expr(&m.args[0], parts(&base.ty).1)?;
        self.loaned.remove(&h.owner);
        let mut code = vec![];
        let current = self.save(v, &mut code);
        assign(
            &mut code,
            h.owner,
            put(&base, self.get(h.key), current.clone()),
        );
        self.write_back(h.owner, &mut code);
        Ok(Some(Entry {
            slot: h.owner,
            key: h.key,
            current,
            code,
        }))
    }
}
