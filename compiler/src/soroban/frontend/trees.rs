//! Local tree collections use one persistent map. Sets store true next to
//! each key. No SDK methods, ABI conversions, or key casts are exposed.
mod batch;
mod bounds;
mod build;
pub(super) use build::{for_item, target};
mod edit;
pub(super) use edit::updates;
mod entry;
pub(super) use entry::Handle;
mod extent;
use super::*;
use calls::host_expr;
use expr::select;
use pattern::append;
use slices::{assign, calc, checked, compare, num};
use types::Tree;

pub(super) fn unknown(init: &E) -> bool {
    matches!(borrows::strip(init), E::Call(c) if matches!(path(&c.func).as_deref(),
        Ok("alloc::collections::BTreeMap::new"|"alloc::collections::BTreeMap::default"|
           "alloc::collections::BTreeSet::new"|"alloc::collections::BTreeSet::default")))
}

fn parts(t: &Ty) -> (&Ty, Option<&Ty>) {
    t.tree_parts().expect("typed local tree")
}

fn flag(b: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(b))
}

pub(super) fn empty(t: &Ty) -> Expr {
    host_expr("map_new", vec![], t.tree_repr()).array_view(t.clone())
}

fn view(v: &Expr) -> Expr {
    v.clone().array_view(v.ty.tree_repr())
}

fn len(v: &Expr) -> Expr {
    host_expr("map_len", vec![view(v)], Ty::U32)
}

fn has(v: &Expr, key: Expr) -> Expr {
    host_expr("map_has", vec![view(v), key], Ty::Bool)
}

fn value(v: &Expr, key: Expr) -> Expr {
    let Some(t) = parts(&v.ty).1 else {
        return key;
    };
    host_expr("map_get", vec![view(v), key], t.clone())
}

pub(super) fn put(v: &Expr, key: Expr, item: Expr) -> Expr {
    host_expr("map_put", vec![view(v), key, item], v.ty.tree_repr()).array_view(v.ty.clone())
}

fn remove(v: &Expr, key: Expr) -> Expr {
    host_expr("map_del", vec![view(v), key], v.ty.tree_repr()).array_view(v.ty.clone())
}

fn pack(k: Expr, v: Expr) -> Expr {
    let ty = Ty::Tuple(vec![k.ty.clone(), v.ty.clone()]);
    Expr::call(Op::Pack(vec![]), vec![k, v], ty)
}

fn pair(v: &Expr, key: Expr) -> Expr {
    match &v.ty {
        Ty::HeapSet(_) => key,
        _ => pack(key.clone(), value(v, key)),
    }
}

fn edge(n: Expr, last: bool) -> Expr {
    if last {
        calc("-", n, num(1))
    } else {
        num(0)
    }
}

pub(super) fn key_at(v: &Expr, pos: Expr) -> Expr {
    host_expr("map_key_by_pos", vec![view(v), pos], parts(&v.ty).0.clone())
}

pub(super) fn val_at(v: &Expr, pos: Expr) -> Expr {
    host_expr(
        "map_val_by_pos",
        vec![view(v), pos],
        parts(&v.ty).1.unwrap().clone(),
    )
}

impl Scope<'_> {
    pub(super) fn tree_ref(&mut self, e: &E, t: &Ty) -> Res<Expr> {
        if self.reference_depth(e) == 0 {
            return Err("an ordered collection lookup needs a borrowed key (&key)".into());
        }
        self.expr(e, Some(t))
    }

    pub(super) fn tree_index(&mut self, v: Expr, key: &E) -> Res<Expr> {
        let mut code = vec![];
        let base = self.save(v, &mut code);
        let k = self.tree_ref(key, parts(&base.ty).0)?;
        let k = self.save(k, &mut code);
        // Rust indexing panics in the guest. Never let an absent key
        // reach map_get, which would signal a host MissingValue error.
        slices::require(&mut code, has(&base, k.clone()));
        Ok(append(code, value(&base, k)))
    }

    pub(super) fn tree_method(&mut self, recv: Expr, id: &str, args: Args) -> Res<Expr> {
        let mut code = vec![];
        let v = self.save(recv, &mut code);
        let (key, t) = parts(&v.ty);
        let map = t.is_some();
        let out = match (map, id, args.as_slice()) {
            (_, "clone", []) => v,
            (_, "len", []) => len(&v),
            (_, "is_empty", []) => compare("==", len(&v), num(0)),
            (true, "contains_key", [arg]) | (false, "contains", [arg]) => {
                has(&v, self.tree_ref(arg, key)?)
            }
            (_, "get", [arg]) | (true, "get_key_value", [arg]) => {
                let input = self.tree_ref(arg, key)?;
                let k = self.save(input, &mut code);
                let present = has(&v, k.clone());
                checked(
                    present,
                    if id == "get" {
                        value(&v, k)
                    } else {
                        pair(&v, k)
                    },
                )
            }
            (true, "first_key_value" | "last_key_value", []) | (false, "first" | "last", []) => {
                let n = self.save(len(&v), &mut code);
                let pos = edge(n.clone(), id.starts_with("last"));
                let k = key_at(&v, pos.clone());
                let result = if map { pack(k, val_at(&v, pos)) } else { k };
                checked(compare(">", n, num(0)), result)
            }
            _ => return Err(format!("unsupported ordered collection operation {id}")),
        };
        Ok(append(code, out))
    }
}
