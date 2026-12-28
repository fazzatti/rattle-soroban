//! A lazy ordered merge advances the smaller side and advances both sides
//! on equality. A discarded comparison crosses no downstream callback.
//! The inspection bound covers compared pairs, including skipped keys.
use super::*;

pub(super) fn source(scope: &Scope<'_>, m: &MethodCall) -> bool {
    matches!(
        m.method.to_string().as_str(),
        "union" | "intersection" | "difference" | "symmetric_difference"
    ) && scope
        .tree_slot(&m.receiver)
        .is_some_and(|slot| matches!(scope.locals[slot as usize], Ty::HeapSet(_)))
}

struct Side {
    base: Expr,
    index: Local,
    end: Expr,
}

impl Side {
    fn new(scope: &mut Scope<'_>, input: Expr, init: &mut Code) -> Res<Self> {
        let base = scope.save(input, init);
        let n = scope.method(base.clone(), "len", vec![], None)?;
        let end = scope.save(n, init);
        Ok(Self {
            base,
            index: Local::new(scope, number(0), init),
            end,
        })
    }

    fn ready(&self) -> Expr {
        predicate("<", self.index.get(), self.end.clone())
    }

    fn key(&self) -> Expr {
        trees::key_at(&self.base, self.index.get())
    }

    fn advance(&self, take: Expr) -> Code {
        let next = binary("+", self.index.get(), number(1), Ty::U32);
        self.index.set(select(take, next, self.index.get()))
    }
}

impl Traversal {
    pub(super) fn merge_sets(
        scope: &mut Scope<'_>,
        m: &MethodCall,
        limit: Option<u32>,
        backwards: bool,
    ) -> Res<Self> {
        if backwards || m.turbofish.is_some() {
            return Err(
                "iterate set algebra in ascending order without method type arguments".into(),
            );
        }
        let op = m.method.to_string();
        count(&op, m.args.len(), 1)?;
        let mut init = vec![];
        let mut body = vec![];
        let source = scope.expr(&m.receiver, None)?;
        let first_size = scope.tree_extent(&source);
        let first = Side::new(scope, source, &mut init)?;
        let other = scope.tree_ref(&m.args[0], &first.base.ty)?;
        // Each comparison consumes at least one distinct key.
        let limit = limit.or_else(|| {
            first_size?
                .checked_add(scope.tree_extent(&other)?)
                .filter(|n| *n <= 4)
        });
        let second = Side::new(scope, other, &mut init)?;
        let yes = || Expr::literal(Ty::Bool, 1);
        let no = || Expr::literal(Ty::Bool, 0);
        let test = match op.as_str() {
            "difference" => first.ready(),
            "intersection" => select(first.ready(), second.ready(), no()),
            _ => select(first.ready(), yes(), second.ready()),
        };
        let left = scope.save(select(first.ready(), first.key(), second.key()), &mut body);
        let right = scope.save(
            select(second.ready(), second.key(), left.clone()),
            &mut body,
        );
        let a = scope.save(
            select(
                first.ready(),
                predicate("<=", left.clone(), right.clone()),
                no(),
            ),
            &mut body,
        );
        let b = scope.save(
            select(
                second.ready(),
                predicate(">=", left.clone(), right.clone()),
                no(),
            ),
            &mut body,
        );
        let mut advance = first.advance(a.clone());
        advance.extend(second.advance(b.clone()));
        let emit = match op.as_str() {
            "difference" => select(a.clone(), predicate("==", b, no()), no()),
            "intersection" => select(a.clone(), b, no()),
            "symmetric_difference" => predicate("!=", a.clone(), b),
            _ => yes(),
        };
        body.extend(unless(emit, vec![], 0));
        let item = scope.save(select(a, left, right), &mut body);
        Ok(Self {
            init,
            body,
            test,
            advance,
            size: None,
            limit,
            place: None,
            depth: 1,
            item: Some(item),
        })
    }
}
