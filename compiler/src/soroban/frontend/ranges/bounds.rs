//! Bound tuples implement RangeBounds for both owned and borrowed endpoints.
//! Preserve the explicit item type even when both ends are unbounded.
use super::*;
use syn::{GenericArgument, PathArguments, Type};

type Endpoint<'a> = Option<(&'a E, bool)>;

fn constructor(e: &E) -> Option<&syn::ExprPath> {
    let path = match borrows::strip(e) {
        E::Call(c) => borrows::strip(&c.func),
        other => other,
    };
    let E::Path(p) = path else { return None };
    let parts = &p.path.segments;
    if p.qself.is_some() || !(parts.len() == 1 || parts.len() == 2 && parts[0].ident == "Bound") {
        return None;
    }
    let id = &parts.last()?.ident;
    (id == "Included" || id == "Excluded" || id == "Unbounded").then_some(p)
}

fn depth(mode: &mut Option<usize>, seen: usize) -> Res<()> {
    if seen > 1 || mode.replace(seen).is_some_and(|prev| prev != seen) {
        return Err("use two owned bounds or two shared bounds of the same type".into());
    }
    Ok(())
}

impl Scope<'_> {
    fn bound_item_type(&self, t: &Type, item: &Ty, mode: &mut Option<usize>) -> Res<()> {
        if matches!(t, Type::Infer(_)) {
            return Ok(());
        }
        let (inner, borrowed) = match t {
            Type::Reference(r) if r.mutability.is_none() => (r.elem.as_ref(), 1),
            _ => (t, 0),
        };
        depth(mode, borrowed)?;
        if self.local_type(inner)? != *item || self.pointer_annotation(inner) {
            return Err(format!("expected a Bound<{item:?}> endpoint"));
        }
        Ok(())
    }

    pub(in crate::soroban::frontend) fn bound_value<'a>(
        &self,
        e: &'a E,
        item: &Ty,
        mode: &mut Option<usize>,
    ) -> Res<Endpoint<'a>> {
        let e = borrows::strip(e);
        let p = constructor(e).ok_or("use Included, Excluded, or Unbounded in a range")?;
        let mut typed = false;
        for part in &p.path.segments {
            if !part.arguments.is_none() {
                if typed {
                    return Err("write the Bound endpoint type once".into());
                }
                self.bound_item_type(bound_parameter(part)?, item, mode)?;
                typed = true;
            }
        }
        let variant = &p.path.segments.last().unwrap().ident;
        match e {
            E::Path(_) if variant == "Unbounded" => Ok(None),
            E::Call(c) if variant != "Unbounded" => {
                count("range bound", c.args.len(), 1)?;
                let x = &c.args[0];
                depth(mode, self.reference_depth(x))?;
                Ok(Some((x, variant == "Included")))
            }
            _ => Err("use Included(value), Excluded(value), or Unbounded".into()),
        }
    }

    pub(in crate::soroban::frontend) fn bound_pair<'a>(
        &self,
        pair: &'a syn::ExprTuple,
        item: &Ty,
        annotation: Option<&Type>,
    ) -> Res<[Endpoint<'a>; 2]> {
        count("range bound pair", pair.elems.len(), 2)?;
        let mut mode = None;
        if let Some(ty) = annotation.filter(|t| !matches!(t, Type::Infer(_))) {
            let Type::Tuple(tuple) = ty else {
                return Err("a slice bound pair needs a tuple type".into());
            };
            count("range bound pair", tuple.elems.len(), 2)?;
            for t in &tuple.elems {
                if matches!(t, Type::Infer(_)) {
                    continue;
                }
                let Type::Path(p) = t else {
                    return Err("expected Bound<u32> in the slice tuple".into());
                };
                let parts = &p.path.segments;
                if p.qself.is_some() || parts.len() != 1 || parts[0].ident != "Bound" {
                    return Err("expected a core::ops::Bound type".into());
                }
                self.bound_item_type(bound_parameter(&parts[0])?, item, &mut mode)?;
            }
        }
        let ends = [
            self.bound_value(&pair.elems[0], item, &mut mode)?,
            self.bound_value(&pair.elems[1], item, &mut mode)?,
        ];
        if mode.is_none() {
            return Err("specify the endpoint type when both bounds are Unbounded".into());
        }
        Ok(ends)
    }

    pub(in crate::soroban::frontend) fn bound_constructors(&self, pair: &syn::ExprTuple) -> bool {
        pair.elems.len() == 2
            && pair.elems.iter().all(|e| {
                constructor(e).is_some_and(|p| {
                    let root = p.path.segments[0].ident.to_string();
                    !self.defs.types.contains_key(&root)
                        && !self.defs.names.local_enums.contains_key(&root)
                        && !self.defs.functions.contains_key(&root)
                        && !self.names.contains_key(&root)
                })
            })
    }
}

fn bound_parameter(part: &syn::PathSegment) -> Res<&Type> {
    if let PathArguments::AngleBracketed(g) = &part.arguments {
        if let Some(GenericArgument::Type(t)) = g.args.first().filter(|_| g.args.len() == 1) {
            return Ok(t);
        }
    }
    Err("expected one Bound endpoint type".into())
}
