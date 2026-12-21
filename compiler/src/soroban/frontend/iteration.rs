//! Separate entry rules from per-item rules for one terminal vector loop.
//! Lowering the executable code uses the ordinary Rust range implementation.
//! The proof pass checks both its control flow and its data dependencies.
use super::*;
use quote::ToTokens;

impl Scope<'_> {
    pub(super) fn specifications(
        &mut self,
        f: &parse::Body,
    ) -> Res<(Vec<Rule>, Option<Iteration>)> {
        let has_item_rules = f.rules.iter().any(|(_, entries)| {
            entries
                .iter()
                .any(|e| matches!(e, E::ForLoop(l) if l.attrs.is_empty()))
        });
        let Some(syn::Stmt::Expr(E::ForLoop(tail), None)) = f.block.stmts.last() else {
            return self.rules(f).map(|rules| (rules, None));
        };
        if !has_item_rules {
            return self.rules(f).map(|rules| (rules, None));
        }
        if !f.public || self.sig.ret != Ty::Void || !tail.attrs.is_empty() {
            return Err(
                "use item rules on a final unbounded for loop in a public unit method".into(),
            );
        }
        let (index, collection) = vector_range(tail)?;
        let Some(position) = self
            .sig
            .args
            .iter()
            .position(|(n, ty)| *n == collection && matches!(ty, Ty::Vec(_)))
        else {
            return Err("the iteration range must use a vector argument".into());
        };
        if self.names.contains_key(&index) || self.defs.constants.contains_key(&index) {
            return Err("the iteration index needs a fresh name".into());
        }
        let mut entry = f.clone();
        let mut item = f.clone();
        entry.rules.clear();
        item.rules.clear();
        for (kind, entries) in &f.rules {
            if let [E::ForLoop(repeat)] = entries.as_slice() {
                if !repeat.attrs.is_empty()
                    || repeat.expr.to_token_stream().to_string()
                        != tail.expr.to_token_stream().to_string()
                    || repeat.pat.to_token_stream().to_string()
                        != tail.pat.to_token_stream().to_string()
                    || repeat.label.is_some()
                {
                    return Err(
                        "item rules must use the same range and index as the final loop".into(),
                    );
                }
                if !matches!(
                    kind.to_string().as_str(),
                    "ensures" | "traps_if" | "reads" | "modifies" | "emits" | "calls" | "uses"
                ) {
                    return Err(format!("{kind} is not a per-item rule"));
                }
                let mut expressions = vec![];
                for stmt in &repeat.body.stmts {
                    let syn::Stmt::Expr(value, _) = stmt else {
                        return Err("an item rule expects expressions".into());
                    };
                    expressions.push(value.clone());
                }
                item.rules.push((kind.clone(), expressions));
            } else {
                if !matches!(
                    kind.to_string().as_str(),
                    "requires_auth" | "traps_if" | "reads" | "calls" | "validates" | "uses"
                ) {
                    return Err(format!("put {kind} inside a per-item rule for this loop"));
                }
                entry.rules.push((kind.clone(), entries.clone()));
            }
        }
        if entry.rules.is_empty() || item.rules.is_empty() {
            return Err("provide separate entry and item rules for this loop".into());
        }
        // Each check starts with just the original arguments. Response
        // indices are local to the entry or the individual iteration.
        let entry_rules = self.rules(&entry)?;
        self.responses.clear();
        let slot = self.bind(&index, Ty::U32, false)?;
        debug_assert_eq!(slot as usize, self.sig.args.len());
        let rules = self.rules(&item)?;
        self.names.remove(&index);
        self.locals.remove(slot as usize);
        self.responses.clear();
        Ok((
            entry_rules,
            Some(Iteration {
                index,
                collection: position as u32,
                rules,
            }),
        ))
    }
}

fn vector_range(tail: &syn::ExprForLoop) -> Res<(String, String)> {
    let invalid = "use a final for i in 0..items.len() loop with a fresh immutable index";
    if let (
        syn::Pat::Ident(i),
        E::Range(syn::ExprRange {
            start: Some(start),
            end: Some(end),
            limits: syn::RangeLimits::HalfOpen(_),
            ..
        }),
    ) = (&*tail.pat, &*tail.expr)
    {
        if let E::MethodCall(m) = &**end {
            if unsigned(start)? == 0
                && tail.label.is_none()
                && i.by_ref.is_none()
                && i.mutability.is_none()
                && i.subpat.is_none()
                && m.method == "len"
                && m.args.is_empty()
                && m.turbofish.is_none()
            {
                return Ok((i.ident.to_string(), path(&m.receiver)?));
            }
        }
    }
    Err(invalid.into())
}
