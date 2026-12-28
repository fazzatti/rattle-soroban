//! Named move closures keep private captured state. Passing the closure
//! by value transfers that state at the consumer's construction, whereas
//! direct calls and explicit reborrows invoke its original environment.
use super::*;
use std::rc::Rc;

impl Scope<'_> {
    pub(super) fn duplicate_capture(&mut self, slot: u32, code: &mut Code) -> u32 {
        let copy = self.locals.len() as u32;
        self.locals.push(self.locals[slot as usize].clone());
        code.extend([Step::Get(slot), Step::Set(copy)]);
        self.snapshot_capacity(slot, copy, code);
        copy
    }

    pub(super) fn transfer_callback(
        &mut self,
        f: Rc<Bound>,
        source: &E,
        code: &mut Code,
    ) -> Res<Rc<Bound>> {
        if let E::Reference(reference) = borrows::strip(source) {
            // Moving an &mut F moves a reference, not F. A later
            // forwarding call must still mutate the original slots.
            let mut alias = f;
            let borrowed = Rc::make_mut(&mut alias);
            if let Some(rule) = &borrowed.rule {
                borrowed.rule = Some(rule.borrow(reference.mutability.is_some())?);
            }
            borrowed.moved.clear();
            borrowed.shared |= reference.mutability.is_none();
            return Ok(alias);
        }
        let mut moved = self.copy_closure(f, code, &mut 256)?;
        if let Some(rule) = &moved.rule {
            let next = rule.consume(self.control.len())?;
            Rc::make_mut(&mut moved).rule = Some(next);
        }
        Ok(moved)
    }

    pub(super) fn copy_closure(
        &mut self,
        f: Rc<Bound>,
        code: &mut Code,
        budget: &mut usize,
    ) -> Res<Rc<Bound>> {
        if f.moved.is_empty() {
            return Ok(f);
        }
        *budget = budget
            .checked_sub(1)
            .ok_or("a closure copy expands at most 256 captured environments")?;
        let mut copy = (*f).clone();
        for key in &copy.moved {
            if let Some(sdk::Handle::Callback(handle)) = copy.handles.get_mut(key) {
                *handle = self.copy_closure(Rc::clone(handle), code, budget)?;
            } else {
                // bind_closure records exactly two kinds of move capture.
                // A non-callback must own a slot in this lexical frame.
                let (slot, _) = copy.names.get_mut(key).expect("moved local capture");
                *slot = self.duplicate_capture(*slot, code);
            }
        }
        Ok(Rc::new(copy))
    }

    pub(in crate::soroban::frontend) fn bind_callback(
        &mut self,
        local: &syn::Local,
        statements: &[syn::Stmt],
        index: usize,
        release: &mut BTreeMap<u32, usize>,
        code: &mut Code,
    ) -> Res<bool> {
        let Some(init) = local.init.as_ref().filter(|init| init.diverge.is_none()) else {
            return Ok(false);
        };
        if !matches!(borrows::strip(&init.expr), E::Closure(_))
            && self.captured(&init.expr).is_none()
        {
            return Ok(false);
        }
        let syn::Pat::Ident(id) = &local.pat else {
            return Err("use an inferred closure binding with a fresh name".into());
        };
        let name = id.ident.to_string();
        if id.by_ref.is_some()
            || id.subpat.is_some()
            || self.env == Some(&name)
            || name == "result"
            || self.defs.storage.contains_key(&name)
        {
            return Err("use an inferred closure binding with a fresh name".into());
        }
        let end = index + borrows::last_use(&statements[index..], &name) + 1;
        let handle = self.callback_binding(&init.expr, code, release, end)?;
        self.names.remove(&name);
        self.handles.insert(name, handle);
        Ok(true)
    }

    fn callback_binding(
        &mut self,
        init: &E,
        code: &mut Code,
        release: &mut BTreeMap<u32, usize>,
        end: usize,
    ) -> Res<sdk::Handle> {
        if let E::Closure(f) = borrows::strip(init) {
            return self
                .bind_closure(f.clone(), code, release, end)
                .map(sdk::Handle::Callback);
        }
        let callback = self.captured(init).expect("callback initializer checked");
        for &slot in &callback.loans {
            self.release_after(release, slot, end);
        }
        self.transfer_callback(callback, init, code)
            .map(sdk::Handle::Callback)
    }
}

// Only free identifiers denote captures. In particular a guard or alias
// with the same name as a closure parameter is not itself captured.
pub(super) fn references(f: &syn::ExprClosure, name: &str) -> bool {
    use syn::visit::{self, Visit};
    struct Read<'a> {
        name: &'a str,
        found: bool,
    }
    impl<'a> Visit<'a> for Read<'_> {
        fn visit_expr_path(&mut self, path: &'a syn::ExprPath) {
            self.found |= path.path.is_ident(self.name);
        }
        fn visit_macro(&mut self, m: &'a syn::Macro) {
            self.found |= borrows::mentions(m.tokens.clone(), self.name);
        }
        fn visit_expr_closure(&mut self, f: &'a syn::ExprClosure) {
            if !f.inputs.iter().any(|p| borrows::binds(p, self.name)) {
                self.visit_expr(&f.body);
            }
        }
        fn visit_block(&mut self, b: &'a syn::Block) {
            for stmt in &b.stmts {
                self.visit_stmt(stmt);
                if self.found
                    || matches!(stmt,syn::Stmt::Local(l) if borrows::binds(&l.pat,self.name))
                {
                    return;
                }
            }
        }
        fn visit_arm(&mut self, arm: &'a syn::Arm) {
            if !borrows::binds(&arm.pat, self.name) {
                visit::visit_arm(self, arm);
            }
        }
        fn visit_expr_if(&mut self, condition: &'a syn::ExprIf) {
            self.visit_expr(&condition.cond);
            if !matches!(borrows::strip(&condition.cond), E::Let(l) if borrows::binds(&l.pat,self.name))
            {
                self.visit_block(&condition.then_branch);
            }
            if let Some((_, otherwise)) = &condition.else_branch {
                self.visit_expr(otherwise);
            }
        }
        fn visit_expr_for_loop(&mut self, f: &'a syn::ExprForLoop) {
            self.visit_expr(&f.expr);
            if !borrows::binds(&f.pat, self.name) {
                self.visit_block(&f.body);
            }
        }
    }
    let mut read = Read { name, found: false };
    read.visit_expr_closure(f);
    read.found
}
