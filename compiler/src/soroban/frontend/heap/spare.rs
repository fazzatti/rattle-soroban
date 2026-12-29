//! A spare-capacity view is a count of uninitialized cells, never an
//! initialized slice of arbitrary contents. A safe write can return a
//! reference to its initialized result. No operation extends Vec::len.
use super::*;
use borrows::{strip, Place};
use sdk::Handle;

#[derive(Clone, Copy)]
pub(in crate::soroban::frontend) struct Spare {
    pub(in crate::soroban::frontend) owner: u32,
    length: u32,
    cell: u32,
    run: u32,
    mutable: bool,
}

impl Scope<'_> {
    fn spare_handle(&self, e: &E) -> Option<Spare> {
        let Handle::Spare(handle) = self.handles.get(&path(strip(e)).ok()?)? else {
            return None;
        };
        Some(*handle)
    }

    fn spare_view(&mut self, source: &E, code: &mut Code) -> Res<Option<Spare>> {
        let E::MethodCall(view) = strip(source) else {
            return Ok(None);
        };
        if view.method != "spare_capacity_mut" {
            return Ok(None);
        }
        let Some(&(owner, _)) = path(strip(&view.receiver))
            .ok()
            .as_ref()
            .and_then(|s| self.names.get(s))
        else {
            return Ok(None);
        };
        let Ty::HeapVec(t) = self.locals[owner as usize].clone() else {
            return Ok(None);
        };
        if self.spec || view.turbofish.is_some() {
            return Err("use a spare-capacity slice in the body".into());
        }
        count("spare_capacity_mut", view.args.len(), 0)?;
        self.writable(&view.receiver)?;
        let count = calc("-", self.capacity_of(owner)?, len(&self.get(owner)));
        let length = self.save_position(count, code);
        Ok(Some(self.spare_storage(owner, length, t, true)))
    }

    pub(in crate::soroban::frontend) fn spare_storage(
        &mut self,
        owner: u32,
        length: u32,
        t: Box<Ty>,
        mutable: bool,
    ) -> Spare {
        // All safe writes to one spare view are exclusive. The scratch
        // locals are never read before a checked initialization.
        let cell = self.locals.len() as u32;
        self.locals.push((*t).clone());
        let run = self.locals.len() as u32;
        self.locals.push(Ty::Slice(t, u32::MAX));
        self.capacities.spares.insert(cell, owner);
        self.capacities.spares.insert(run, owner);
        Spare {
            owner,
            length,
            cell,
            run,
            mutable,
        }
    }

    pub(in crate::soroban::frontend) fn spare_owner(&self, slot: u32) -> Option<u32> {
        self.capacities.spares.get(&slot).copied()
    }

    pub(in crate::soroban::frontend) fn bind_spare(
        &mut self,
        local: &syn::Local,
        stmts: &[syn::Stmt],
        code: &mut Code,
    ) -> Res<Option<(u32, usize)>> {
        let Some(init) = &local.init else {
            return Ok(None);
        };
        let Some(spare) = self.spare_view(&init.expr, code)? else {
            return Ok(None);
        };
        let syn::Pat::Ident(id) = &local.pat else {
            return Err("bind the spare slice to an inferred local".into());
        };
        let name = id.ident.to_string();
        if id.by_ref.is_some()
            || id.subpat.is_some()
            || init.diverge.is_some()
            || self.env == Some(&name)
            || self.handles.contains_key(&name)
            || self.defs.storage.contains_key(&name)
            || name == "result"
        {
            return Err("use a fresh name for a spare-capacity slice".into());
        }
        self.names.remove(&name);
        self.handles.insert(name.clone(), Handle::Spare(spare));
        self.loaned.insert(spare.owner);
        Ok(Some((spare.owner, borrows::last_use(stmts, &name))))
    }

    pub(super) fn spare_size(&self, m: &syn::ExprMethodCall) -> Res<Option<Expr>> {
        let Some(spare) = self.spare_handle(&m.receiver) else {
            return Ok(None);
        };
        self.available(spare.cell)?;
        self.available(spare.run)?;
        let op = m.method.to_string();
        count(&op, m.args.len(), 0)?;
        let n = self.get(spare.length);
        match op.as_str() {
            "len" => Ok(Some(n)),
            "is_empty" => Ok(Some(compare("==", n, num(0)))),
            _ => Err("spare capacity exposes only length and checked initialization".into()),
        }
    }

    pub(in crate::soroban::frontend) fn write_spare(
        &mut self,
        m: &syn::ExprMethodCall,
    ) -> Res<Option<(Place, Expr)>> {
        let op = m.method.to_string();
        if !matches!(
            op.as_str(),
            "write" | "write_copy_of_slice" | "write_clone_of_slice"
        ) {
            return Ok(None);
        }
        let (view, index) = match strip(&m.receiver) {
            E::Index(ix) => (&*ix.expr, Some(&*ix.index)),
            receiver => (receiver, None),
        };
        let mut code = vec![];
        let spare = if let Some(handle) = self.spare_handle(view) {
            handle
        } else if let Some(handle) = self.spare_view(view, &mut code)? {
            handle
        } else {
            return Ok(None);
        };
        count(&op, m.args.len(), 1)?;
        if !spare.mutable {
            return Err("write to a boxed scratch slice through a mutable binding".into());
        }
        if self.spec || m.turbofish.is_some() || (op == "write") != index.is_some() {
            return Err(
                "write one spare cell by index or initialize the entire spare slice".into(),
            );
        }
        self.available(spare.cell)?;
        self.available(spare.run)?;
        let temporary = self.loaned.insert(spare.owner);
        let t = self.locals[spare.cell as usize].clone();
        let n = self.get(spare.length);
        let (slot, value) = if let Some(i) = index {
            let at = self.expr(i, Some(&Ty::U32))?;
            require(&mut code, compare("<", at, n));
            (spare.cell, self.expr(&m.args[0], Some(&t))?)
        } else {
            let arg = strip(&m.args[0]);
            let source = match arg {
                E::Reference(r) => strip(&r.expr),
                e => e,
            };
            let hint = match source {
                E::Array(a) => Some(Ty::Array(Box::new(t.clone()), a.elems.len() as u32)),
                E::Repeat(r) => Some(Ty::Array(Box::new(t.clone()), unsigned(&r.len)?)),
                _ => None,
            };
            let data = self.expr(arg, hint.as_ref())?;
            if !matches!(data.ty.sequence(),Some((inner,_)) if *inner==t) {
                return Err("spare slice initialization requires matching element types".into());
            }
            let data = self.save(data, &mut code);
            require(&mut code, compare("==", len(&data), n));
            (
                spare.run,
                data.array_view(self.locals[spare.run as usize].clone()),
            )
        };
        if temporary {
            self.loaned.remove(&spare.owner);
        }
        assign(&mut code, slot, value);
        Ok(Some((Place::whole(slot), append(code, self.get(slot)))))
    }
}
