//! Logs::add and the deprecated Logs::log take real arguments on a
//! release build. Their message must be a static Rust str, and the
//! values a borrowed slice of already converted SDK words.
use super::*;

impl Scope<'_> {
    fn static_tail(&self, block: &syn::Block) -> bool {
        let Some((syn::Stmt::Expr(tail, None), prefix)) = block.stmts.split_last() else {
            return false;
        };
        // Do not resolve an inner shadowing declaration in the outer
        // scope. A literal has no binding to resolve.
        literal(tail)
            || (!prefix.iter().any(|s| matches!(s, syn::Stmt::Local(_)))
                && self.static_message(tail))
    }

    pub(in super::super) fn static_message(&self, input: &E) -> bool {
        match borrows::strip(input) {
            E::Path(_) => {
                let Ok(key) = path(borrows::strip(input)) else {
                    return false;
                };
                match self.names.get(&key) {
                    Some((slot, _)) => self.static_messages.contains(slot),
                    None => self.defs.static_strings.contains(&key),
                }
            }
            E::Reference(r) if r.mutability.is_none() => self.static_message(&r.expr),
            E::Block(block) => self.static_tail(&block.block),
            E::If(if_) if !matches!(borrows::strip(&if_.cond), E::Let(_)) => {
                self.static_tail(&if_.then_branch)
                    && if_
                        .else_branch
                        .as_ref()
                        .is_some_and(|(_, other)| self.static_message(other))
            }
            other => literal(other),
        }
    }

    pub(in super::super) fn remember_message(&mut self, slot: u32, pat: &syn::Pat, input: &E) {
        if matches!(pat, syn::Pat::Ident(p) if p.mutability.is_none()) && self.static_message(input)
        {
            self.static_messages.insert(slot);
        }
    }

    pub(in super::super) fn borrowed_text(&mut self, input: &E) -> Res<Expr> {
        // A direct const can use its original Rust literal without
        // allocating and converting an intermediate SDK String.
        if let Ok(key) = path(borrows::strip(input)) {
            if !self.names.contains_key(&key) && self.defs.static_strings.contains(&key) {
                return self.expr(&self.defs.constants[&key].1, None);
            }
        }
        let value = self.expr(input, None)?;
        if value.ty == Ty::String && self.static_message(input) {
            // An unannotated alias can already have an SDK String view.
            let bytes = calls::host_expr("string_to_bytes", vec![value], Ty::Bytes);
            return Ok(bytes.array_view(Ty::Text(u32::MAX)));
        }
        text::capacity(&value)?;
        Ok(value)
    }

    pub(in super::super) fn log_arguments(&mut self, message: &E, values: &E) -> Res<Expr> {
        if !self.static_message(message) {
            return Err("use a literal message or a static &str binding for Logs".into());
        }
        let mut code = vec![];
        let msg = self.expr(message, None)?;
        if !matches!(borrows::strip(message), E::Lit(_) | E::Path(_)) {
            code.extend(msg.code);
            code.push(Step::Drop);
        }
        let values = borrows::strip(values);
        if let E::Reference(r) = values {
            if let E::Array(array) = borrows::strip(&r.expr) {
                // Avoid materializing a host vector just to discard it.
                // The inline array elements still run in source order.
                for element in &array.elems {
                    let item = self.native_element(element, &Ty::Val)?;
                    code.extend(item.code);
                    code.push(Step::Drop);
                }
                return Ok(pattern::append(code, Expr::void()));
            }
        }
        let values_expr = self.native_slice(values, Ty::Val)?;
        code.extend(values_expr.code);
        code.push(Step::Drop);
        Ok(pattern::append(code, Expr::void()))
    }
}
