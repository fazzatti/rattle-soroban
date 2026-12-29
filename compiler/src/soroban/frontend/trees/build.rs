//! A conversion from a fixed array inserts in source order. When two
//! keys compare equal, the second value replaces the first.
use super::*;
use syn::{GenericArgument, PathArguments, Type};

pub(in crate::soroban::frontend) fn for_item(tree: Tree, item: &Ty) -> Res<Ty> {
    let (key, t) = match (tree, item) {
        (Tree::Map, Ty::Tuple(fields)) if fields.len() == 2 => (&fields[0], Some(&fields[1])),
        (Tree::Map, _) => return Err("BTreeMap expects (key, value) pairs".into()),
        (Tree::Set, k) => (k, None),
    };
    key.tree_key()?;
    let k = Box::new(key.clone());
    Ok(match t {
        Some(t) => Ty::HeapMap(k, Box::new(t.clone())),
        None => Ty::HeapSet(k),
    })
}

pub(super) fn item_type(t: &Ty) -> Ty {
    let (k, v) = parts(t);
    match v {
        None => k.clone(),
        Some(t) => Ty::Tuple(vec![k.clone(), t.clone()]),
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn put_item(
        &mut self,
        base: &Expr,
        item: Expr,
        code: &mut Code,
    ) -> Res<Expr> {
        let item = item.expect(&item_type(&base.ty))?;
        let (key, val) = if matches!(base.ty, Ty::HeapMap(..)) {
            let pair = self.save(item, code);
            (
                self.project(pair.clone(), "0".into())?,
                self.project(pair, "1".into())?,
            )
        } else {
            (item, flag(true))
        };
        Ok(put(base, key, val))
    }

    fn construct_tree(&mut self, tree: Tree, input: &E, hint: Option<&Ty>) -> Res<Expr> {
        let mut code = vec![];
        let mut out = hint.map(empty);
        // Avoid allocating an intermediate array, or even a pair, for
        // literal entries. host map_put evaluates key before value.
        if let E::Array(a) = input {
            arrays::bounded(a.elems.len() as u32)?;
            for e in &a.elems {
                let (k, v) = match (tree, e) {
                    (Tree::Map, E::Tuple(p)) if p.elems.len() == 2 => {
                        let types = out.as_ref().map(|v| parts(&v.ty));
                        (
                            self.expr(&p.elems[0], types.map(|t| t.0))?,
                            self.expr(&p.elems[1], types.and_then(|t| t.1))?,
                        )
                    }
                    (Tree::Map, _) => {
                        let ty = out.as_ref().map(|v| item_type(&v.ty));
                        let input = self.expr(e, ty.as_ref())?;
                        let pair = self.save(input, &mut code);
                        let ty = for_item(tree, &pair.ty)?;
                        let base = out.get_or_insert_with(|| empty(&ty));
                        let next = self.put_item(base, pair, &mut code)?;
                        *base = self.save(next, &mut code);
                        continue;
                    }
                    (Tree::Set, _) => (
                        self.expr(e, out.as_ref().map(|v| parts(&v.ty).0))?,
                        flag(true),
                    ),
                };
                if out.is_none() {
                    let item = if tree == Tree::Map {
                        Ty::Tuple(vec![k.ty.clone(), v.ty.clone()])
                    } else {
                        k.ty.clone()
                    };
                    out = Some(empty(&for_item(tree, &item)?));
                }
                let base = out.as_ref().unwrap();
                // Bind each entry before lowering the next one. A later
                // initializer can mutate locals used by an earlier one.
                out = Some(self.save(put(base, k, v), &mut code));
            }
        } else {
            let value = self.expr(input, None)?;
            let (item, n) = value
                .ty
                .array()
                .ok_or("construct an ordered collection from an array")?;
            arrays::bounded(n)?;
            let ty = for_item(tree, item)?;
            let mut base = empty(&ty);
            let array = self.save(value, &mut code);
            for i in 0..n {
                base = self.put_item(&base, arrays::item(array.clone(), num(i)), &mut code)?;
            }
            out = Some(base);
        }
        let out = out.ok_or("an empty ordered collection needs concrete type arguments")?;
        out.ty.valid(self.defs)?;
        Ok(append(code, out))
    }

    pub(in crate::soroban::frontend) fn tree_call(
        &mut self,
        c: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let E::Path(p) = &*c.func else {
            return Ok(None);
        };
        let Some(tree) = Tree::path(&p.path) else {
            return Ok(None);
        };
        let seg = &p.path.segments;
        if seg.len() != 4 || p.qself.is_some() || !seg[3].arguments.is_none() {
            return Err("expected an ordered collection constructor".into());
        }
        let args = &seg[2].arguments;
        let explicit = match args {
            PathArguments::None => None,
            _ => Some(tree.resolve(args, |t| self.local_type(t))?),
        };
        let t = explicit.as_ref().or_else(|| hint.filter(|t| tree.is(t)));
        if let Some(t) = t {
            t.valid(self.defs)?;
        }
        let name = seg[3].ident.to_string();
        let args = c.args.iter().collect::<Args>();
        Ok(Some(match (name.as_str(), args.as_slice()) {
            ("new" | "default", []) => {
                let unresolved = match tree {
                    Tree::Map => Ty::HeapMap(Box::new(Ty::Void), Box::new(Ty::Void)),
                    Tree::Set => Ty::HeapSet(Box::new(Ty::Void)),
                };
                empty(t.unwrap_or(&unresolved))
            }
            ("from", [input]) => self.construct_tree(tree, input, t)?,
            _ => return Err(format!("unsupported ordered collection constructor {name}")),
        }))
    }
}
pub(in crate::soroban::frontend) fn target(
    scope: &Scope<'_>,
    params: &[&GenericArgument],
    hint: Option<&Ty>,
    item: &Ty,
) -> Res<Option<Ty>> {
    let (kind, arguments) = match params {
        [] | [GenericArgument::Type(Type::Infer(_))] => match hint {
            Some(Ty::HeapMap(..)) => (Tree::Map, None),
            Some(Ty::HeapSet(_)) => (Tree::Set, None),
            _ => return Ok(None),
        },
        [GenericArgument::Type(Type::Path(t))]
            if t.qself.is_none() && t.path.segments.len() == 3 =>
        {
            let Some(tree) = Tree::path(&t.path) else {
                return Ok(None);
            };
            (tree, Some(&t.path.segments[2].arguments))
        }
        _ => return Ok(None),
    };
    let expected = for_item(kind, item)?;
    if let Some(args) = arguments {
        let PathArguments::AngleBracketed(g) = args else {
            return Err("collect into a tree with type arguments".into());
        };
        let (key, val) = parts(&expected);
        count(
            "ordered collection type",
            g.args.len(),
            1 + usize::from(val.is_some()),
        )?;
        for (arg, t) in g.args.iter().zip(std::iter::once(key).chain(val)) {
            match arg {
                GenericArgument::Type(Type::Infer(_)) => {}
                GenericArgument::Type(ty) if scope.local_type(ty)? == *t => {}
                _ => return Err("collect into a tree with the iterator element type".into()),
            }
        }
    } else if hint != Some(&expected) {
        return Err("tree annotation must match the iterator element type".into());
    }
    Ok(Some(expected))
}
