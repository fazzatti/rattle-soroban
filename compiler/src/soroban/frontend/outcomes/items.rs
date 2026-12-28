//! Pure unary Option and Result methods used as function items. Keep
//! the reference depth supplied by the traversal: iter().any sees &T,
//! whereas a consuming array map passes T to its callback.
use super::*;

struct Item<'a> {
    result: bool,
    method: String,
    borrowed: bool,
    owner: &'a syn::PathSegment,
}

fn explicit_payloads(owner: &syn::PathSegment) -> bool {
    let syn::PathArguments::AngleBracketed(params) = &owner.arguments else {
        return false;
    };
    params
        .args
        .iter()
        .all(|arg| matches!(arg,syn::GenericArgument::Type(t) if !matches!(t, syn::Type::Infer(_))))
}

fn item(expr: &E) -> Option<Item<'_>> {
    let E::Path(p) = expr else { return None };
    if p.qself.is_some() || p.path.segments.len() != 2 {
        return None;
    }
    let owner = &p.path.segments[0];
    let result = match owner.ident.to_string().as_str() {
        "Option" => false,
        "Result" => true,
        _ => return None,
    };
    let id = &p.path.segments[1];
    if !id.arguments.is_none() {
        return None;
    }
    let method = id.ident.to_string();
    let borrowed = match (result, method.as_str()) {
        (false, "is_some" | "is_none") | (true, "is_ok" | "is_err") => true,
        (_, "unwrap" | "unwrap_or_default" | "flatten" | "transpose")
        | (false, "unzip")
        | (true, "ok" | "err" | "unwrap_err") => false,
        _ => return None,
    };
    Some(Item {
        result,
        method,
        borrowed,
        owner,
    })
}

impl Scope<'_> {
    fn outcome_item(&mut self, f: Item<'_>, v: Expr, depth: usize, hint: Option<&Ty>) -> Res<Expr> {
        let name = f.owner.ident.to_string();
        if depth != usize::from(f.borrowed) {
            let mode = if f.borrowed {
                "a shared reference"
            } else {
                "an owned value"
            };
            return Err(format!("{name}::{} needs {mode}", f.method));
        }
        let Some((ok, err)) = outcomes::parts(&v.ty).filter(|(_, e)| e.is_some() == f.result)
        else {
            return Err(format!("expected a {name} receiver"));
        };
        if let syn::PathArguments::AngleBracketed(params) = &f.owner.arguments {
            count(&name, params.args.len(), 1 + usize::from(f.result))?;
            for (expected, actual) in params.args.iter().zip(std::iter::once(ok).chain(err)) {
                let syn::GenericArgument::Type(t) = expected else {
                    return Err(format!("expected a type in {name}"));
                };
                if !matches!(t, syn::Type::Infer(_)) && self.local_type(t)? != *actual {
                    return Err(format!("{name}::{} has the wrong payload type", f.method));
                }
            }
        }
        let value = self.method(v, &f.method, vec![], hint)?;
        match hint {
            Some(t) => value.expect(t),
            None => Ok(value),
        }
    }

    pub(in super::super) fn outcome_callback(
        &mut self,
        callee: &E,
        values: &[Expr],
        references: &[usize],
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(f) = item(callee) else {
            return Ok(None);
        };
        count(&f.method, values.len(), 1)?;
        self.outcome_item(
            f,
            values[0].clone(),
            references.first().copied().unwrap_or(0),
            hint,
        )
        .map(Some)
    }

    pub(in super::super) fn outcome_call(
        &mut self,
        c: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(f) = item(&c.func) else {
            return Ok(None);
        };
        count(&f.method, c.args.len(), 1)?;
        let depth = self.reference_depth(&c.args[0]);
        let expected = if explicit_payloads(f.owner) {
            let E::Path(p) = &*c.func else { unreachable!() };
            Some(self.local_type(&conversions::owner(&p.path))?)
        } else {
            None
        };
        let v = self.expr(&c.args[0], expected.as_ref())?;
        self.outcome_item(f, v, depth, hint).map(Some)
    }
}
