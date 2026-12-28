//! Match ergonomics for Option and Result. Pattern tests inspect a
//! snapshot. A selected mutable binding writes to the original container.
use super::*;
use views::View;

impl Scope<'_> {
    pub(super) fn scrutinee<'e>(
        &mut self,
        expr: &'e E,
        hint: Option<&Ty>,
    ) -> Res<(Expr, &'e E, View)> {
        if let Some(endpoint) = self.prng_endpoint(expr)? {
            return Ok((endpoint.discriminant(), expr, View::Owned));
        }
        if let Some((value, mode)) = self.entry_scrutinee(expr)? {
            return Ok((value, expr, mode));
        }
        if let Some((value, mode)) = self.match_guard(expr)? {
            return Ok((value, expr, mode));
        }
        if self.shared_collection_item(expr) {
            return Ok((self.expr(expr, hint)?, expr, View::Shared));
        }
        if let Some((v, mode)) = self.mutable_item(expr)? {
            return Ok((v, expr, mode));
        }
        if let Some((v, mode)) = self.split_views(expr)? {
            return Ok((v, expr, mode));
        }
        let reference = match expr {
            E::Reference(r) => Some((&*r.expr, r.mutability.is_some())),
            E::Paren(p) => return self.scrutinee(&p.expr, hint),
            _ => views::view(expr)?,
        };
        let Some((root, exclusive)) = reference else {
            let value = self.expr(expr, hint)?;
            let mode =
                if self.defs.enum_layout(&value.ty).is_some() && self.reference_depth(expr) > 0 {
                    match path(expr).ok().and_then(|id| self.names.get(&id)) {
                        Some(&(slot, true)) => View::Exclusive(slot),
                        _ => View::Shared,
                    }
                } else {
                    View::Owned
                };
            return Ok((value, expr, mode));
        };
        let v = if matches!(expr, E::MethodCall(m) if self.box_view(m).is_some()) {
            self.expr(expr, hint)?
        } else {
            self.expr(root, hint)?
        };
        if outcomes::parts(&v.ty).is_none() && self.defs.enum_layout(&v.ty).is_none() {
            if exclusive {
                return Err("match a mutable Option or Result".into());
            }
            return Ok((self.expr(expr, hint)?, expr, View::Owned));
        }
        let view = if exclusive {
            if self.spec {
                return Err("mutable views belong in the contract body".into());
            }
            View::Exclusive(self.pattern_slot(root)?)
        } else {
            View::Shared
        };
        Ok((v, root, view))
    }

    pub(super) fn split_payload(
        &self,
        choice: &mut Pat,
        modes: [slices::pieces::Location; 2],
        alternatives: bool,
    ) -> Res<Vec<(String, View, bool)>> {
        let mut out = vec![];
        if let Pat::TupleStruct(v) = choice {
            if v.path.segments.last().unwrap().ident == "Some" && v.elems.len() == 1 {
                let Pat::Tuple(fields) = &mut v.elems[0] else {
                    if matches!(&v.elems[0], Pat::Wild(_)) {
                        return Ok(out);
                    }
                    return Err("destructure both split pieces in the Some pattern".into());
                };
                count("split pattern", fields.elems.len(), 2)?;
                for (p, loc) in fields.elems.iter_mut().zip(modes) {
                    let view = loc.mode();
                    match p {
                        Pat::Wild(_) => {}
                        Pat::Reference(r)
                            if r.mutability.is_none() && matches!(view, View::Shared) =>
                        {
                            *p = (*r.pat).clone()
                        }
                        Pat::Ident(id)
                            if id.mutability.is_none()
                                && id.by_ref.is_none()
                                && id.subpat.is_none() =>
                        {
                            if alternatives && view.place(false).is_some() {
                                return Err(
                                    "split alternative mutable bindings into separate arms".into(),
                                );
                            }
                            out.push((id.ident.to_string(), view, false));
                        }
                        _ => return Err("use names or _ for each split piece".into()),
                    }
                }
            }
        }
        Ok(out)
    }

    pub(super) fn match_view(
        &mut self,
        choice: &mut Pat,
        source: &E,
        view: View,
        alternatives: bool,
    ) -> Res<Option<(String, View, bool)>> {
        if matches!(view, View::MapEntry(..) | View::MapEdge(..)) {
            return Self::entry_pattern(choice, view, alternatives);
        }
        let Pat::TupleStruct(variant) = choice else {
            return Ok(None);
        };
        if variant.elems.len() != 1 {
            return Ok(None);
        }
        let name = variant.path.segments.last().unwrap().ident.to_string();
        if !matches!(name.as_str(), "Some" | "Ok" | "Err")
            || (name == "Err" && matches!(view, View::Window(..)))
        {
            return Ok(None);
        }
        let payload = &mut variant.elems[0];
        if let Pat::Reference(r) = payload {
            if !matches!(view, View::Shared) || r.mutability.is_some() {
                return Err("expected a variant binding on an owned value. A shared payload pattern needs a shared scrutinee".into());
            }
            *payload = (*r.pat).clone();
            return Ok(None);
        }
        let Pat::Ident(id) = payload else {
            if !matches!(view, View::Owned)
                && !matches!(
                    payload,
                    Pat::Wild(_) | Pat::Lit(_) | Pat::Range(_) | Pat::Path(_)
                )
            {
                return Err("bind a borrowed payload before destructuring it".into());
            }
            return Ok(None);
        };
        if id.ident == "None" {
            return Ok(None);
        }
        let view = if id.by_ref.take().is_some() {
            if !matches!(view, View::Owned) {
                return Err("omit ref on an already borrowed payload".into());
            }
            if id.mutability.take().is_some() {
                if self.spec {
                    return Err("mutable views belong in the contract body".into());
                }
                View::Exclusive(self.pattern_slot(source)?)
            } else {
                View::Shared
            }
        } else {
            view
        };
        if matches!(view, View::Owned) {
            return Ok(None);
        }
        // PeekMut is an owned guard. Rust binds the guard itself as mut
        // before dereferencing it, unlike an ordinary &mut T payload.
        if id.subpat.is_some() || id.mutability.is_some() && !matches!(view, View::Priority(..)) {
            return Err("use a single binding for a borrowed payload".into());
        }
        if alternatives && view.place(false).is_some() {
            return Err("split alternative mutable bindings into separate arms".into());
        }
        Ok(Some((id.ident.to_string(), view, name == "Err")))
    }

    pub(super) fn link_payload(&mut self, binding: (String, View, bool), base: u32) -> Res<()> {
        let (name, mode, failed) = binding;
        let &(slot, _) = self
            .names
            .get(&name)
            .filter(|(slot, _)| *slot >= base)
            .ok_or("expected a borrowed payload binding")?;
        if let View::MapEntry(owner, key) | View::MapEdge(owner, key) = mode {
            self.attach_entry(slot, owner, key, failed);
            return Ok(());
        }
        self.references.insert(slot, 1);
        if let Some(place) = mode.place(failed) {
            if !matches!(mode, View::Priority(..)) {
                self.names.insert(name, (slot, true));
            }
            self.loaned.insert(place.slot);
            self.aliases.insert(slot, place);
        }
        Ok(())
    }
}
