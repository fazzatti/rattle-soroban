//! Keep Rust's comparison order, key caching, tie policy and early exit.
//! Even a singleton must call a key projection exactly once.
use super::*;
use terminal::{none, some};

impl Traversal {
    pub(super) fn choose_by(
        &mut self,
        scope: &mut Scope<'_>,
        item: Expr,
        id: &str,
        f: &E,
        tail: &mut Code,
    ) -> Res<Expr> {
        let best = Local::new(scope, none(&item.ty, scope.defs)?, &mut self.init);
        let found = outcomes::present(&best.get());
        let prior = outcomes::get(&best.get(), &item.ty);
        let keep = if id.starts_with("min") { "<=" } else { ">" };
        let mut update = vec![];
        let retain = if id.ends_with("_key") {
            let key = scope.callback_with_setup(
                f,
                vec![item.clone()],
                &[self.depth + 1],
                None,
                Some(&mut self.init),
            )?;
            order::comparable(&key.ty)?;
            let key = scope.save(key, tail);
            let saved = Local::fresh(scope, key.ty.clone());
            update.extend(saved.set(key.clone()));
            predicate(keep, saved.get(), key)
        } else {
            let ord = scope.callback_with_setup(
                f,
                vec![prior, item.clone()],
                &[self.depth + 1; 2],
                Some(&Ty::Ordering),
                Some(&mut self.init),
            )?;
            predicate(keep, ord, order::value(0))
        };
        let use_prior = select(found, retain, Expr::literal(Ty::Bool, 0));
        update.extend(best.set(some(item)));
        update.extend(Expr::void().code);
        tail.extend(use_prior.code);
        tail.push(Step::If(Expr::void().code, update));
        tail.push(Step::Drop);
        Ok(best.get())
    }

    pub(super) fn sorted(
        &mut self,
        scope: &mut Scope<'_>,
        item: Expr,
        id: &str,
        args: &[&E],
        tail: &mut Code,
    ) -> Res<Expr> {
        let current = if id == "is_sorted_by_key" {
            // This projection consumes the item. In contrast min_by_key
            // and max_by_key borrow it.
            let key = scope.callback_with_setup(
                args[0],
                vec![item],
                &[self.depth],
                None,
                Some(&mut self.init),
            )?;
            scope.save(key, tail)
        } else {
            item
        };
        let prior = Local::fresh(scope, current.ty.clone());
        let valid = Local::new(scope, Expr::literal(Ty::Bool, 1), &mut self.init);
        let seen = Local::new(scope, Expr::literal(Ty::Bool, 0), &mut self.init);
        let test = if id == "is_sorted_by" {
            scope.callback_with_setup(
                args[0],
                vec![prior.get(), current.clone()],
                &[self.depth + 1; 2],
                Some(&Ty::Bool),
                Some(&mut self.init),
            )?
        } else {
            scope.arithmetic("<=", prior.get(), current.clone())?
        };
        let ordered = select(seen.get(), test, Expr::literal(Ty::Bool, 1));
        tail.extend(unless(ordered, valid.set(Expr::literal(Ty::Bool, 0)), 1));
        tail.extend(prior.set(current));
        tail.extend(seen.set(Expr::literal(Ty::Bool, 1)));
        Ok(valid.get())
    }
}
