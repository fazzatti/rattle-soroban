//! Local Rust map iteration yields (&K,&V), (&K,&mut V), or (K,V).
//! Bind direct for-loop patterns without packing a temporary host tuple.
use super::*;
use types::Tree;

pub(super) fn projection(scope: &Scope<'_>, m: &MethodCall) -> bool {
    let Some(slot) = scope.tree_slot(&m.receiver) else {
        return false;
    };
    m.method == "range"
        || matches!(scope.locals[slot as usize], Ty::HeapMap(..))
            && matches!(
                m.method.to_string().as_str(),
                "keys" | "values" | "values_mut" | "into_keys" | "into_values" | "range_mut"
            )
}

pub(super) struct Source<'a> {
    pub value: Expr,
    pub projection: &'a str,
    pub shared: bool,
    pub owner: Option<u32>,
    pub range: Option<&'a E>,
}

impl Traversal {
    pub(super) fn ordered(
        scope: &mut Scope<'_>,
        source: Source<'_>,
        limit: Option<u32>,
        backwards: bool,
        pat: Option<&syn::Pat>,
    ) -> Res<Self> {
        let mut init = vec![];
        let mut body = vec![];
        let limit = limit.or_else(|| scope.tree_extent(&source.value));
        let base = scope.save(source.value, &mut init);
        let bounds = source
            .range
            .map(|r| scope.key_bounds(&base, r, true, &mut init))
            .transpose()?;
        let n = scope.method(base.clone(), "len", vec![], None)?;
        let end = scope.save(n, &mut init);
        let index = Local::new(scope, number(0), &mut init);
        let pos = if backwards {
            let offset = binary("-", end.clone(), index.get(), Ty::U32);
            scope.save(binary("-", offset, number(1), Ty::U32), &mut body)
        } else {
            index.get()
        };
        let mut place = None;
        let key = trees::key_at(&base, pos.clone());
        let key = if let Some(bounds) = bounds {
            let key = scope.save(key, &mut body);
            body.extend(unless(bounds.includes(key.clone()), vec![], 0));
            key
        } else {
            key
        };
        let mut depth = usize::from(source.shared);
        let item = if matches!(base.ty, Ty::HeapSet(_)) {
            if source.owner.is_some() {
                return Err("a set cannot yield mutable keys".into());
            }
            Some(key)
        } else {
            let mut key = key;
            let v = trees::val_at(&base, pos);
            if let Some(owner) = source.owner {
                let saved = scope.save_position(key, &mut body);
                key = scope.get(saved);
                place = Some(borrows::Place::tree(owner, saved));
            }
            match source.projection {
                "keys" | "into_keys" => Some(key),
                "values" | "into_values" | "values_mut" => Some(v),
                _ => {
                    if let Some(syn::Pat::Tuple(p)) = pat {
                        count("map iterator pair", p.elems.len(), 2)?;
                        scope.bind_shared(&p.elems[0], key, depth, &mut body)?;
                        if let Some(owner) = place.take() {
                            match &p.elems[1] {
                                syn::Pat::Ident(id)
                                    if id.by_ref.is_none() && id.subpat.is_none() =>
                                {
                                    scope.bind_borrow(&id.ident, owner, v, &mut body)?
                                }
                                syn::Pat::Wild(_) => {}
                                _ => return Err("bind a mutable map value by name".into()),
                            }
                        } else {
                            scope.bind_shared(&p.elems[1], v, depth, &mut body)?;
                        }
                        None
                    } else {
                        if place.is_some() {
                            return Err(
                                "destructure the key and value of each mutable entry".into()
                            );
                        }
                        let pair = scope.pair_value(key, v, [depth, depth], &mut body);
                        depth = 0;
                        Some(pair)
                    }
                }
            }
        };
        Ok(Self {
            init,
            test: predicate("<", index.get(), end.clone()),
            body,
            advance: index.change("+"),
            size: source.range.is_none().then_some(Size::Exact(end)),
            limit,
            place,
            depth,
            item,
        })
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn extend_tree(
        &mut self,
        slot: u32,
        source: &E,
        limit: Option<u32>,
    ) -> Res<Expr> {
        let pipe = Pipeline::parse(self, source).unwrap_or(Pipeline {
            source,
            fallible: false,
            by_ref: None,
            adapters: vec![],
        });
        self.loaned.insert(slot);
        let mut walk = pipe.start(self, limit, false, None)?;
        self.loaned.remove(&slot);
        let item = walk.item.take().unwrap();
        if walk.place.is_some()
            || walk.depth > 1
            || self.pair_depths(&item).is_some_and(|d| d != [1, 1])
        {
            return Err("extend needs owned or shared entries".into());
        }
        let base = self.get(slot);
        let tree = if matches!(base.ty, Ty::HeapMap(..)) {
            Tree::Map
        } else {
            Tree::Set
        };
        let ty = trees::for_item(tree, &item.ty)?;
        self.inference.constrain(&base, &ty);
        let mut tail = vec![];
        let next = self.put_item(&base.expect(&ty)?, item, &mut tail)?;
        slices::assign(&mut tail, slot, next);
        tail.extend(Expr::void().code);
        walk.finish(tail, Expr::void())
    }
}
