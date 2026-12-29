//! Fuse the count of a simple scalar comparison. The ordinary pipeline
//! still type-checks the argument, capture and receiver. Keep callbacks
//! with side effects, indirect reads or short bounds on the usual path.
use super::*;

fn binding(p: &syn::Pat) -> Option<String> {
    match p {
        syn::Pat::Reference(r) if r.mutability.is_none() => binding(&r.pat),
        syn::Pat::Ident(i) if i.subpat.is_none() => Some(i.ident.to_string()),
        _ => None,
    }
}

fn argument(scope: &Scope<'_>, name: &str) -> Option<Expr> {
    let &(slot, _) = scope.names.get(name)?;
    if scope.iterator_results.contains_key(&slot) || scope.aliases.contains_key(&slot) {
        return None;
    }
    Some(Expr::one(
        scope.locals[slot as usize].clone(),
        Step::Get(slot),
    ))
}

impl Pipeline<'_> {
    pub(super) fn filtered_count(
        &self,
        scope: &Scope<'_>,
        m: &MethodCall,
        bound: Option<u32>,
    ) -> Option<Expr> {
        if m.method != "count"
            || m.turbofish.is_some()
            || !m.args.is_empty()
            || self.by_ref != Some(false)
        {
            return None;
        }
        let [filter] = self.adapters.as_slice() else {
            return None;
        };
        if filter.method != "filter" {
            return None;
        }
        let E::Closure(f) = strip_parens(filter.args.first()?) else {
            return None;
        };
        let E::Binary(cmp) = strip_parens(&f.body) else {
            return None;
        };
        let item = binding(f.inputs.first()?)?;
        if path(&cmp.left).ok()? != item {
            return None;
        }
        let rhs = path(&cmp.right).ok()?;
        if rhs == item {
            return None;
        }
        let op = match cmp.op {
            syn::BinOp::Lt(_) => "<",
            syn::BinOp::Le(_) => "<=",
            syn::BinOp::Gt(_) => ">",
            syn::BinOp::Ge(_) => ">=",
            syn::BinOp::Eq(_) => "==",
            syn::BinOp::Ne(_) => "!=",
            _ => return None,
        };
        let array = argument(scope, &path(self.source).ok()?)?;
        let value = argument(scope, &rhs)?;
        let Ty::Array(elem, n) = &array.ty else {
            return None;
        };
        if *n == 0
            || *n > 24
            || bound.is_some_and(|max| max < *n)
            || **elem != value.ty
            || **elem == Ty::U8
        {
            return None;
        }
        let inner = match elem.as_ref() {
            Ty::NonZero(t) => t.as_ref(),
            t => t,
        };
        if !matches!(inner.integer(), Some((8 | 16 | 32, _))) {
            return None;
        }
        Some(Expr::call(
            Op::Tally(op.into()),
            vec![array, value],
            Ty::U32,
        ))
    }
}
