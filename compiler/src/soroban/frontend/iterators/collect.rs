//! Iterator terminals which consume into Rust allocation-backed locals.
//! Evaluate each source item once, then append in iteration order.
use super::*;
use syn::{GenericArgument, Type};

fn vector(scope: &Scope<'_>, arg: &GenericArgument, item: &Ty) -> Res<bool> {
    match arg {
        GenericArgument::Type(Type::Path(t))
            if t.qself.is_none() && t.path.segments.len() == 3 && types::alloc_vec(&t.path) =>
        {
            Ok(scope
                .heap_type(&t.path.segments[2].arguments)?
                .is_none_or(|t| t == *item))
        }
        _ => Ok(false),
    }
}
fn inferred(v: &GenericArgument) -> bool {
    matches!(v, GenericArgument::Type(Type::Infer(_)))
}

impl Scope<'_> {
    pub(in super::super) fn collect_sequence(
        &self,
        params: &[&GenericArgument],
        hint: Option<&Ty>,
        item: &Ty,
    ) -> Res<Ty> {
        let vector = heap::ty(item);
        let deque = Ty::HeapDeque(Box::new(item.clone()));
        let list = Ty::HeapList(Box::new(item.clone()));
        let expected = match params {
            [] | [GenericArgument::Type(Type::Infer(_))] => match hint {
                Some(t) if t == &vector || t == &deque || t == &list => return Ok(t.clone()),
                Some(Ty::HeapDeque(_)) => "VecDeque",
                Some(Ty::HeapList(_)) => "LinkedList",
                _ => "alloc::vec::Vec",
            },
            [GenericArgument::Type(Type::Path(t))]
                if t.qself.is_none()
                    && t.path.segments.len() == 3
                    && (types::alloc_vec(&t.path)
                        || types::alloc_deque(&t.path)
                        || types::alloc_list(&t.path)) =>
            {
                let args = &t.path.segments[2].arguments;
                if args.is_none() {
                    return Err("collect needs an element type or an inferred placeholder".into());
                }
                let (target, name) = if types::alloc_deque(&t.path) {
                    (deque, "VecDeque")
                } else if types::alloc_list(&t.path) {
                    (list, "LinkedList")
                } else {
                    (vector, "alloc::vec::Vec")
                };
                if self.heap_type(args)?.is_none_or(|t| t == *item) {
                    return Ok(target);
                }
                name
            }
            _ => "alloc::vec::Vec",
        };
        Err(format!(
            "collect into {expected} with the iterator element type"
        ))
    }
}

impl Traversal {
    pub(super) fn collect_into(
        mut self,
        scope: &mut Scope<'_>,
        m: &MethodCall,
        hint: Option<&Ty>,
        item: Expr,
    ) -> Res<Expr> {
        let id = m.method.to_string();
        let args = m.args.iter().collect::<Vec<_>>();
        let partition = id == "partition";
        count(&id, args.len(), usize::from(partition))?;
        if self.depth != 0 || scope.pair_depths(&item).is_some() {
            return Err("use copied() or cloned() before collecting references".into());
        }
        let params = m
            .turbofish
            .as_ref()
            .map(|g| g.args.iter().collect::<Vec<_>>())
            .unwrap_or_default();
        let mut tail = vec![];
        item.ty.general_value()?;
        if id == "collect" {
            if let Some(t) = trees::target(scope, &params, hint, &item.ty)? {
                let result = Local::new(scope, trees::empty(&t), &mut self.init);
                let next = scope.put_item(&result.get(), item, &mut tail)?;
                tail.extend(result.set(next));
                tail.extend(Expr::void().code);
                return self.finish(tail, result.get());
            }
            let priority = match params.as_slice() {
                [] | [GenericArgument::Type(Type::Infer(_))] => {
                    matches!(hint, Some(Ty::BinaryHeap(t)) if **t == item.ty)
                }
                [GenericArgument::Type(Type::Path(t))]
                    if t.qself.is_none()
                        && t.path.segments.len() == 3
                        && types::alloc_heap(&t.path) =>
                {
                    let args = &t.path.segments[2].arguments;
                    if args.is_none() || scope.heap_type(args)?.is_some_and(|t| t != item.ty) {
                        return Err("collect a BinaryHeap with the iterator element type".into());
                    }
                    true
                }
                _ => false,
            };
            let target = if priority {
                Ty::BinaryHeap(Box::new(item.ty.clone()))
            } else {
                scope.collect_sequence(&params, hint, &item.ty)?
            };
            let mut empty = heap::empty(&item.ty);
            if empty.ty != target {
                empty = empty.array_view(target);
            }
            let result = Local::new(scope, empty, &mut self.init);
            tail.extend(result.set(heap::pushed(result.get(), item)));
            tail.extend(Expr::void().code);
            let limit = self.limit;
            let value = self.finish(tail, result.get())?;
            return if priority {
                scope.build_priority(value, limit)
            } else {
                Ok(value)
            };
        }
        let (a, b) = match &item.ty {
            _ if partition => (&item.ty, &item.ty),
            Ty::Tuple(items) if items.len() == 2 => (&items[0], &items[1]),
            _ => return Err("unzip needs pairs".into()),
        };
        let ty = Ty::Tuple(vec![heap::ty(a), heap::ty(b)]);
        let fits = match params.as_slice() {
            [] => hint.is_none_or(|t| *t == ty),
            [t, f] if partition => vector(scope, t, a)? && inferred(f),
            [x, y, l, r] if !partition => {
                inferred(x) && inferred(y) && vector(scope, l, a)? && vector(scope, r, b)?
            }
            _ => false,
        };
        if !fits {
            return Err(format!(
                "{id} into a pair of Rust vectors with matching elements"
            ));
        }
        let left = Local::new(scope, heap::empty(a), &mut self.init);
        let right = Local::new(scope, heap::empty(b), &mut self.init);
        let push = |slot: &Local, x| slot.set(heap::pushed(slot.get(), x));
        if partition {
            let yes = scope.callback_with_setup(
                args[0],
                vec![item.clone()],
                &[1],
                Some(&Ty::Bool),
                Some(&mut self.init),
            )?;
            tail.extend(yes.code);
            let mut l = push(&left, item.clone());
            let mut r = push(&right, item);
            l.extend(Expr::void().code);
            r.extend(Expr::void().code);
            tail.push(Step::If(l, r));
        } else {
            tail.extend(push(&left, scope.project(item.clone(), "0".into())?));
            tail.extend(push(&right, scope.project(item, "1".into())?));
            tail.extend(Expr::void().code);
        }
        self.finish(
            tail,
            Expr::call(Op::Pack(vec![]), vec![left.get(), right.get()], ty),
        )
    }
}
