//! Combine adjacent filters only when the first predicate is a total
//! primitive comparison and cannot observe any later callback effect.
//! The mutable predicate still runs in order on precisely its old inputs.
//! A following primitive dedup can keep its last output in a Wasm local.
use super::*;
use iterators::Local;
use syn::ExprMethodCall as Call;

fn primitive_filter(filter: &E) -> bool {
    let E::Closure(f) = filter else { return false };
    let (Some(pat), E::Binary(test)) = (f.inputs.first(), borrows::strip(&f.body)) else {
        return false;
    };
    if !matches!(
        test.op,
        syn::BinOp::Eq(_)
            | syn::BinOp::Ne(_)
            | syn::BinOp::Lt(_)
            | syn::BinOp::Le(_)
            | syn::BinOp::Gt(_)
            | syn::BinOp::Ge(_)
    ) || !matches!(&*test.right, E::Lit(_))
    {
        return false;
    }
    match (pat, borrows::strip(&test.left)) {
        (syn::Pat::Reference(p), E::Path(x)) => {
            matches!(&*p.pat,syn::Pat::Ident(i) if x.path.is_ident(&i.ident))
        }
        (syn::Pat::Ident(i), E::Unary(x)) => {
            matches!(x.op, syn::UnOp::Deref(_))
                && matches!(&*x.expr,E::Path(p) if p.path.is_ident(&i.ident))
        }
        _ => false,
    }
}

fn next<'a>(stmt: Option<&'a syn::Stmt>, name: &str, op: &str, argc: usize) -> Option<&'a Call> {
    let syn::Stmt::Expr(E::MethodCall(m), Some(_)) = stmt? else {
        return None;
    };
    (m.method == op
        && m.args.len() == argc
        && m.turbofish.is_none()
        && matches!(&*m.receiver,E::Path(p) if p.path.is_ident(name)))
    .then_some(m)
}

fn increment(local: &Local) -> Code {
    local.set(calc("+", local.get(), num(1)))
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn adjacent_filters(
        &mut self,
        first: &Call,
        rest: &[syn::Stmt],
        code: &mut Code,
    ) -> Res<usize> {
        if self.spec
            || first.method != "retain"
            || first.turbofish.is_some()
            || first.args.len() != 1
            || !primitive_filter(&first.args[0])
        {
            return Ok(0);
        }
        let Ok(name) = path(&first.receiver) else {
            return Ok(0);
        };
        let Some(edit) = next(rest.first(), &name, "retain_mut", 1) else {
            return Ok(0);
        };
        let Some(&(slot, true)) = self.names.get(&name) else {
            return Ok(0);
        };
        let Ty::HeapVec(t) = self.locals[slot as usize].clone() else {
            return Ok(0);
        };
        if !t.primitive() || self.aliases.contains_key(&slot) {
            return Ok(0);
        }
        self.available(slot)?;
        let dedup = next(rest.get(1), &name, "dedup", 0);
        let limit = expr::loop_bound(&first.attrs)?;
        let second = expr::loop_bound(&edit.attrs)?;
        let final_limit = dedup
            .map(|m| expr::loop_bound(&m.attrs))
            .transpose()?
            .flatten();
        // Combining an annotated loop with an unannotated one must not
        // hide an unbounded loop from the proof checker.
        if limit.is_some() != second.is_some()
            || dedup.is_some() && second.is_some() != final_limit.is_some()
        {
            return Ok(0);
        }
        let source = self.save(self.get(slot), code);
        let n = self.save(len(&source), code);
        // A failure of the first pass precedes all mutable callbacks.
        if let Some(bound) = limit {
            require(code, compare("<=", n.clone(), num(bound)));
        }
        let index = Local::new(self, num(0), code);
        let mut body = vec![];
        let current = self.save_position(item(source, index.get()), &mut body);
        self.loaned.insert(slot);
        let test = self.callback(
            &first.args[0],
            vec![self.get(current)],
            true,
            Some(&Ty::Bool),
        )?;
        let keep = self.inline(
            &edit.args[0],
            vec![self.get(current)],
            &[1],
            Some(&Ty::Bool),
            Some(code),
            Some(borrows::Place::whole(current)),
        )?;
        self.loaned.remove(&slot);

        let mut passed = vec![];
        if let Some(bound) = second.filter(|v| limit.is_none_or(|n| *v < n)) {
            let count = Local::new(self, num(0), code);
            require(&mut passed, compare("<", count.get(), num(bound)));
            passed.extend(increment(&count));
        }
        assign(code, slot, empty(&t));
        let mut accept = vec![];
        let tail = final_limit
            .filter(|v| limit.is_none_or(|n| *v < n) && second.is_none_or(|n| *v < n))
            .map(|bound| {
                let count = Local::new(self, num(0), code);
                accept.extend(increment(&count));
                compare("<=", count.get(), num(bound))
            });
        let mut put = vec![];
        assign(&mut put, slot, pushed(self.get(slot), self.get(current)));
        if dedup.is_some() {
            let previous = Local::new(self, Expr::default_value(&t)?, code);
            let seen = Local::new(self, Expr::literal(Ty::Bool, 0), code);
            let different = compare("!=", previous.get(), self.get(current));
            let first_or_different = select(seen.get(), different, Expr::literal(Ty::Bool, 1));
            put.extend(previous.set(self.get(current)));
            put.extend(seen.set(Expr::literal(Ty::Bool, 1)));
            put.extend(Expr::void().code);
            accept.extend(first_or_different.code);
            accept.push(Step::If(put, Expr::void().code));
        } else {
            accept.extend(put);
            accept.extend(Expr::void().code);
        }
        passed.extend(keep.code);
        passed.push(Step::If(accept, Expr::void().code));
        body.extend(test.code);
        body.push(Step::If(passed, Expr::void().code));
        body.push(Step::Drop);
        body.extend(increment(&index));
        body.extend(Expr::void().code);
        code.extend(expr::bounded(
            compare("<", index.get(), n).code,
            body,
            limit,
        )?);
        code.push(Step::Drop);
        if let Some(guard) = tail {
            require(code, guard);
        }
        Ok(1 + usize::from(dedup.is_some()))
    }
}
