//! Match only endpoints borrowed from a custom GenRange parameter.
//! The discriminator is a private control value. No Bound reaches the
//! wire, and a payload slot is linked as a reference only in its arm.
use super::*;

impl Scope<'_> {
    pub(super) fn bound_arm(
        &mut self,
        value: &Expr,
        bound: &prng::Endpoint,
        pat: &Pat,
        prefix: &mut Code,
        base: u32,
    ) -> Res<(Pattern, Expr)> {
        const EXPECTED: &str = "match the GenRange bound with Included, Excluded or Unbounded";
        let (name, payload) = match pat {
            Pat::Wild(_) => return Ok((vec![], flag(true))),
            Pat::Paren(p) => return self.bound_arm(value, bound, &p.pat, prefix, base),
            Pat::Ident(p)
                if p.ident == "Unbounded"
                    && p.subpat.is_none()
                    && p.by_ref.is_none()
                    && p.mutability.is_none() =>
            {
                (p.ident.to_string(), None)
            }
            Pat::Path(p) if p.qself.is_none() => {
                (p.path.to_token_stream().to_string().replace(' ', ""), None)
            }
            Pat::TupleStruct(p) if p.qself.is_none() => {
                count("Bound payload", p.elems.len(), 1)?;
                (
                    p.path.to_token_stream().to_string().replace(' ', ""),
                    Some(&p.elems[0]),
                )
            }
            _ => return Err(EXPECTED.into()),
        };
        let variant = name.strip_prefix("Bound::").unwrap_or(&name);
        let tag = match (variant, payload) {
            ("Unbounded", None) => 0,
            ("Included", Some(_)) => 1,
            ("Excluded", Some(_)) => 2,
            _ => return Err(EXPECTED.into()),
        };
        let mut test = self.arithmetic("==", value.clone(), Expr::literal(Ty::U32, tag))?;
        let mut cases = vec![Case::Variant(variant.to_owned(), 3)];
        if let Some(pat) = payload {
            let (inner, reference) = match pat {
                Pat::Reference(r) if bound.borrowed() && r.mutability.is_none() => {
                    (r.pat.as_ref(), None)
                }
                Pat::Ident(i)
                    if bound.borrowed()
                        && i.by_ref.is_none()
                        && i.subpat.is_none()
                        && i.mutability.is_none() =>
                {
                    (pat, Some(i.ident.to_string()))
                }
                Pat::Wild(_) => (pat, None),
                _ if bound.borrowed() || matches!(pat, Pat::Reference(_)) => {
                    return Err("use a shared Bound payload binding or clone the endpoint".into())
                }
                _ => (pat, None),
            };
            let (nested, check) = self.arm(&bound.payload(), inner, prefix, base)?;
            if let Some(name) = reference {
                if let Some(&(slot, _)) = self.names.get(&name).filter(|(slot, _)| *slot >= base) {
                    self.references.insert(slot, 1);
                }
            }
            if !nested.is_empty() {
                test = then(test, check);
                cases.extend(nested);
            }
        }
        Ok((cases, test))
    }
}
