//! A fixed input array is an upper bound on the number of distinct keys.
//! Reuse that proof for small direct loops in plain Rust, where there is
//! no explicit #[bounded] attribute. A mutable binding only qualifies
//! when every subsequent use preserves the key set.
use super::*;
use syn::visit::{self, Visit};

struct Preserved<'a> {
    name: &'a syn::Ident,
    valid: bool,
}

impl<'ast> Visit<'ast> for Preserved<'_> {
    fn visit_expr(&mut self, e: &'ast E) {
        if !self.valid {
            return;
        }
        let owner = |e: &E| matches!(borrows::strip(e),E::Path(p) if p.path.is_ident(self.name));
        match e {
            E::MethodCall(m)
                if owner(&m.receiver)
                    && matches!(
                        m.method.to_string().as_str(),
                        "iter"
                            | "iter_mut"
                            | "values"
                            | "values_mut"
                            | "keys"
                            | "range"
                            | "range_mut"
                            | "len"
                            | "is_empty"
                            | "contains"
                            | "contains_key"
                            | "get"
                            | "get_key_value"
                    ) =>
            {
                for arg in &m.args {
                    self.visit_expr(arg);
                }
            }
            E::Index(ix) if owner(&ix.expr) => self.visit_expr(&ix.index),
            _ if owner(e) => self.valid = false,
            _ => visit::visit_expr(self, e),
        }
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        if borrows::mentions(m.tokens.clone(), &self.name.to_string()) {
            self.valid = false;
        }
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn tree_extent(&self, v: &Expr) -> Option<u32> {
        let [Step::Get(slot)] = v.code.as_slice() else {
            return None;
        };
        self.tree_sizes.get(slot).copied()
    }

    pub(in crate::soroban::frontend) fn remember_tree(
        &mut self,
        dst: u32,
        pat: &syn::Pat,
        init: &E,
        rest: &[syn::Stmt],
    ) {
        if !matches!(self.locals[dst as usize], Ty::HeapMap(..) | Ty::HeapSet(_)) {
            return;
        }
        let (syn::Pat::Ident(id), E::Call(c)) = (pat, borrows::strip(init)) else {
            return;
        };
        let E::Path(p) = &*c.func else {
            return;
        };
        if Tree::path(&p.path).is_none()
            || p.path.segments.len() != 4
            || p.path.segments[3].ident != "from"
        {
            return;
        }
        let Some(E::Array(a)) = c.args.first() else {
            return;
        };
        let n = a.elems.len() as u32;
        if n > 4 {
            return;
        }
        if id.mutability.is_some() {
            let mut check = Preserved {
                name: &id.ident,
                valid: true,
            };
            for stmt in rest {
                check.visit_stmt(stmt);
                if !check.valid {
                    return;
                }
            }
        }
        self.tree_sizes.insert(dst, n);
    }
}
