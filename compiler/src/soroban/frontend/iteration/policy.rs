//! Signature and context traversals of a custom account have unrelated
//! lengths. The context transition observes a local SDK map on entry and
//! exit and an arbitrary key. None of those bindings enter the guest.
use super::*;

const SHAPE: &str = "use for (index, previous, updated, key) in 0..contexts.len() with four fresh bindings after the signature rules";

// A read frame is fixed before the step. The output map may occur in
// the conclusion, never in old(...) or in a permission for the step.
fn available(code: &[Step], updated: u32, after: bool) -> bool {
    code.iter().all(|step| match step {
        Step::Get(k) => after || *k != updated,
        Step::Old(body) | Step::Block(body) => available(body, updated, false),
        Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
            available(a, updated, after) && available(b, updated, after)
        }
        _ => true,
    })
}

impl Scope<'_> {
    pub(super) fn signed_rules(
        &mut self,
        f: &parse::Body,
        first: &syn::ExprForLoop,
        index: String,
    ) -> Res<(Vec<Rule>, Option<Iteration>)> {
        let mut signatures = f.clone();
        let mut contexts = f.clone();
        signatures.rules.clear();
        contexts.rules.clear();
        let mut bindings: Option<Vec<String>> = None;
        for clause in &f.rules {
            let (kind, entries) = clause;
            let [E::ForLoop(rule)] = entries.as_slice() else {
                signatures.rules.push(clause.clone());
                continue;
            };
            let syn::Pat::Tuple(tuple) = &*rule.pat else {
                signatures.rules.push(clause.clone());
                continue;
            };
            if !matches!(kind.to_string().as_str(), "reads" | "ensures")
                || tuple.elems.len() != 4
                || !tuple.attrs.is_empty()
                || !rule.attrs.is_empty()
            {
                return Err(SHAPE.into());
            }
            let names = tuple
                .elems
                .iter()
                .map(|pat| match pat {
                    syn::Pat::Ident(id) if immutable(id) => Ok(id.ident.to_string()),
                    _ => Err(SHAPE),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut range = rule.clone();
            *range.pat = tuple.elems[0].clone();
            let (_, collection) = vector_range(&range)?;
            if path(collection)? != self.sig.args[2].0
                || bindings.as_ref().is_some_and(|prior| *prior != names)
                || names.iter().any(|n| {
                    n == &index || self.names.contains_key(n) || self.defs.constants.contains_key(n)
                })
                || names.iter().collect::<BTreeSet<_>>().len() != 4
            {
                return Err(SHAPE.into());
            }
            bindings = Some(names);
            contexts.rules.push((kind.clone(), expressions(rule)?));
        }
        let (rules, mut plan) =
            self.item_rules(&signatures, first, index, 1, Traversal::Signatures)?;
        if let Some(names) = bindings {
            let [.., syn::Stmt::Local(local), syn::Stmt::Expr(E::ForLoop(_), None), _] =
                f.block.stmts.as_slice()
            else {
                return Err(SHAPE.into());
            };
            let init = self.expr(&local.init.as_ref().ok_or(SHAPE)?.expr, None)?;
            let Ty::Map(key, _) = &init.ty else {
                return Err("a context transition needs a fresh Map::new before the loop".into());
            };
            if init.code != Expr::call(Op::Host("map_new".into()), vec![], init.ty.clone()).code {
                return Err("the initial policy map must be empty".into());
            }
            let start = self.locals.len();
            for (name, ty) in
                names
                    .iter()
                    .zip([Ty::U32, init.ty.clone(), init.ty.clone(), *key.clone()])
            {
                self.bind(name, ty, false)?;
            }
            let item = self.rules(&contexts)?;
            let updated = start as u32 + 2;
            if !item.iter().all(|rule| {
                available(&rule.condition, updated, true)
                    && rule.effects.iter().all(|effect| {
                        available(&effect.when, updated, false)
                            && available(&effect.args, updated, false)
                    })
            }) {
                return Err("the updated policy map is only available after the step".into());
            }
            self.locals.truncate(start);
            for id in &names {
                self.names.remove(id);
            }
            plan.as_mut().unwrap().next = Some(Box::new(Iteration {
                index: names[0].clone(),
                collection: 2,
                kind: Traversal::Policy {
                    map: init.ty,
                    slot: None,
                },
                rules: item,
                next: None,
            }));
        }
        Ok((rules, plan))
    }
}
