//! A nested call frame for first-success batching. In this frame the
//! second vector denotes the remaining offers when a new scan starts.
use super::*;

const FRAME: &str = "batch calls require reads {} and one nested calls frame with #[consume_on_success] on the inner range";
const INDICES: &str = "batch calls need two distinct vector arguments and two fresh indices";

pub(super) fn nested(outer: &syn::ExprForLoop) -> Option<&syn::ExprForLoop> {
    match &outer.body.stmts[..] {
        [syn::Stmt::Expr(E::ForLoop(inner), _)]
            if inner
                .attrs
                .iter()
                .any(|a| a.path().is_ident("consume_on_success")) =>
        {
            Some(inner)
        }
        _ => None,
    }
}

impl Scope<'_> {
    pub(super) fn paired_calls(
        &mut self,
        f: &parse::Body,
        first: &syn::ExprForLoop,
        second: &syn::ExprForLoop,
    ) -> Res<(Vec<Rule>, Option<Iteration>)> {
        let [(reads, empty), (calls, outer)] = &f.rules[..] else {
            return Err(FRAME.into());
        };
        let [syn::Stmt::Expr(E::If(branch), _)] = &second.body.stmts[..] else {
            return Err(FRAME.into());
        };
        if !f.public
            || f.custom_auth
            || self.sig.ret != Ty::Void
            || reads != "reads"
            || !empty.is_empty()
            || calls != "calls"
            || outer.len() != 1
            || !branch.attrs.is_empty()
            || !matches!(&second.attrs[..], [a] if matches!(&a.meta,syn::Meta::Path(_)))
        {
            return Err(FRAME.into());
        }

        let (index, left) = vector_range(first)?;
        let (inner, right) = vector_range(second)?;
        let position = |v: &E| -> Res<u32> {
            let name = path(v)?;
            self.sig
                .args
                .iter()
                .position(|(id, ty)| *id == name && matches!(ty, Ty::Vec(_)))
                .map(|n| n as u32)
                .ok_or_else(|| INDICES.to_owned())
        };
        let collection = position(left)?;
        let remaining = position(right)?;
        if collection == remaining
            || index == inner
            || [&index, &inner].into_iter().any(|i| {
                self.names.contains_key(i)
                    || self.defs.constants.contains_key(i)
                    || self.literals.contains_key(i)
                    || self.defs.storage.contains_key(i)
            })
        {
            return Err(INDICES.into());
        }

        let mut entry = f.clone();
        entry.rules.truncate(1);
        let entry = self.rules(&entry)?;
        self.responses.clear();
        let mut step = f.clone();
        step.rules = vec![(calls.clone(), vec![E::If(branch.clone())])];
        let base = self.locals.len();
        self.bind(&index, Ty::U32, false)?;
        self.bind(&inner, Ty::U32, false)?;
        let mut rules = self.rules(&step)?;
        self.names.remove(&inner);
        self.names.remove(&index);
        self.locals.truncate(base);
        self.responses.clear();
        if !matches!(
            rules[0].effects.as_slice(),
            [Expected {
                op: Op::External(Invocation {
                    method: Some(_),
                    fallible: true,
                    ..
                }),
                ..
            }]
        ) {
            return Err(
                "a consume_on_success scan needs a single conditional try_ client call".into(),
            );
        }
        rules[0].text = rules::spelling(&outer[0]);
        Ok((
            entry,
            Some(Iteration {
                index,
                collection,
                kind: Traversal::Pairs { inner, remaining },
                rules,
                next: None,
            }),
        ))
    }
}
