//! Separate entry and item rules for a terminal vector loop or a
//! read-then-delegate pair over a single SDK signer snapshot.
//! Lowering the executable code uses the ordinary range or iterator implementation.
//! The proof pass checks both its control flow and its data dependencies.
use super::*;
use quote::ToTokens;

mod pairs;
mod policy;

fn expressions(rule: &syn::ExprForLoop) -> Res<Vec<E>> {
    let mut expressions = vec![];
    for stmt in &rule.body.stmts {
        let syn::Stmt::Expr(value, _) = stmt else {
            return Err("an item rule expects expressions".into());
        };
        expressions.push(value.clone());
    }
    Ok(expressions)
}

impl Scope<'_> {
    pub(super) fn specifications(
        &mut self,
        f: &parse::Body,
    ) -> Res<(Vec<Rule>, Option<Iteration>)> {
        let ordinary = |scope: &mut Self| scope.rules(f).map(|rules| (rules, None));
        let Some(first) = f
            .rules
            .iter()
            .flat_map(|(_, entries)| entries)
            .find_map(|e| match e {
                E::ForLoop(rule) if rule.attrs.is_empty() => Some(rule),
                _ => None,
            })
        else {
            return ordinary(self);
        };
        if let Some(second) = pairs::nested(first) {
            return self.paired_calls(f, first, second);
        }
        if f.custom_auth {
            // The signers come from the current authorization frame, not
            // from a parameter or a local name in the executable body.
            let (index, source) = vector_range(first)?;
            if matches!(self.sig.args.as_slice(), [_,(id,Ty::Vec(_)),(_,Ty::Vec(_))] if path(source).as_ref()==Ok(id))
            {
                return self.signed_rules(f, first, index);
            }
            if self.expr(source, None)?.code != Iteration::delegated_signers().code {
                return Err(
                    "account item rules need 0..env.custom_account().get_delegated_signers().len()"
                        .into(),
                );
            }
            return self.item_rules(
                f,
                first,
                index,
                self.sig.args.len() as u32,
                Traversal::Delegated,
            );
        }
        let (tail, kind) = match f.block.stmts.as_slice() {
            [.., syn::Stmt::Expr(E::ForLoop(tail), None)] => (tail, Traversal::Independent),
            // One insertion fold followed by saving its count and returning
            // Ok. The proof checks the complete instruction sequence.
            [.., syn::Stmt::Expr(E::ForLoop(tail), None), _, _]
                if matches!(self.sig.ret, Ty::Result(..)) =>
            {
                (tail, Traversal::Membership)
            }
            _ => return ordinary(self),
        };
        if !f.public
            || (kind == Traversal::Independent && self.sig.ret != Ty::Void)
            || !tail.attrs.is_empty()
        {
            return Err(
                "use item rules on a final unbounded for loop in a public unit method".into(),
            );
        }
        // SDK iter() yields an element. Take its proof-only index from
        // the first indexed rule, keeping the two bindings distinct.
        let range = if matches!(&*tail.expr, E::MethodCall(_)) {
            first
        } else {
            tail
        };
        let (index, source) = vector_range(range)?;
        let collection = path(source)?;
        if let E::MethodCall(m) = &*tail.expr {
            let direct = matches!(&*tail.pat, syn::Pat::Ident(item)
                if immutable(item) && item.ident != index);
            if !direct
                || tail.label.is_some()
                || m.method != "iter"
                || !m.attrs.is_empty()
                || !m.args.is_empty()
                || m.turbofish.is_some()
                || path(&m.receiver).as_deref() != Ok(collection.as_str())
            {
                return Err("use a final for item in items.iter() with a distinct index in for i in 0..items.len() rules".into());
            }
        }
        let Some(position) = self
            .sig
            .args
            .iter()
            .position(|(n, ty)| *n == collection && matches!(ty, Ty::Vec(_)))
        else {
            return Err("the iteration range must use a vector argument".into());
        };
        self.item_rules(f, range, index, position as u32, kind)
    }

    fn item_rules(
        &mut self,
        f: &parse::Body,
        range: &syn::ExprForLoop,
        index: String,
        collection: u32,
        traversal: Traversal,
    ) -> Res<(Vec<Rule>, Option<Iteration>)> {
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
                        != range.expr.to_token_stream().to_string()
                    || repeat.pat.to_token_stream().to_string()
                        != range.pat.to_token_stream().to_string()
                    || repeat.label.is_some()
                {
                    return Err(
                        "item rules must use the same range and index as the final loop".into(),
                    );
                }
                let permitted = match kind.to_string().as_str() {
                    "ensures" | "traps_if" | "reads" => true,
                    "apply" | "cover" => traversal == Traversal::Independent,
                    "modifies" | "renews" | "emits" | "calls" | "uses" => !f.custom_auth,
                    "authorizes" => f.custom_auth,
                    "validates" => traversal == Traversal::Signatures,
                    _ => false,
                };
                if !permitted {
                    return Err(format!("{kind} is not a per-item rule"));
                }
                item.rules.push((kind.clone(), expressions(repeat)?));
            } else {
                let final_count = traversal == Traversal::Membership
                    && matches!(kind.to_string().as_str(), "ensures" | "modifies");
                // The entry proves only the prefix before the loop. A
                // witnessed refusal there terminates the entire call.
                // A successful prefix alone says nothing about later items.
                let refusal = traversal == Traversal::Independent
                    && kind == "cover"
                    && matches!(&entries[..], [E::Assign(c)] if matches!(&*c.right, E::Tuple(_)));
                if !final_count
                    && !refusal
                    && !matches!(
                        kind.to_string().as_str(),
                        "requires_auth" | "traps_if" | "reads" | "calls" | "validates" | "uses"
                    )
                {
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
                collection,
                kind: traversal,
                rules,
                next: None,
            }),
        ))
    }
}

fn immutable(i: &syn::PatIdent) -> bool {
    i.attrs.is_empty() && i.by_ref.is_none() && i.mutability.is_none() && i.subpat.is_none()
}

fn vector_range(tail: &syn::ExprForLoop) -> Res<(String, &E)> {
    let invalid = "use a final for i in 0..items.len() loop with a fresh immutable index";
    let (
        syn::Pat::Ident(i),
        E::Range(syn::ExprRange {
            start: Some(start),
            end: Some(end),
            limits: syn::RangeLimits::HalfOpen(_),
            ..
        }),
    ) = (&*tail.pat, &*tail.expr)
    else {
        return Err(invalid.into());
    };
    let E::MethodCall(m) = &**end else {
        return Err(invalid.into());
    };
    if unsigned(start)? != 0
        || tail.label.is_some()
        || !immutable(i)
        || m.method != "len"
        || !m.args.is_empty()
        || m.turbofish.is_some()
    {
        return Err(invalid.into());
    }
    Ok((i.ident.to_string(), &m.receiver))
}
