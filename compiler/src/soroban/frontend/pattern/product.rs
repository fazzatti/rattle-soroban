//! Match tuples, record fields and fixed arrays in source order. A
//! partial product needs an explicit fallback unless a complete pattern
//! also covers it. All field reads are dominated by enclosing tag tests.
use super::*;

impl Scope<'_> {
    fn parts<'a>(&self, value: &Expr, pat: &'a Pat) -> Res<Vec<(&'a Pat, Expr)>> {
        let (n, items) = match (pat, &value.ty) {
            (Pat::Tuple(p), Ty::Void) if p.elems.is_empty() => return Ok(vec![]),
            (Pat::Tuple(p), Ty::Tuple(items)) => (items.len(), &p.elems),
            (Pat::Slice(p), Ty::Array(_, n)) => (*n as usize, &p.elems),
            (Pat::TupleStruct(p), ty) if self.record_pattern(&p.path, ty)? => {
                let Some((fields, false)) = self.defs.record_fields(ty) else {
                    return Err("expected a tuple record pattern".into());
                };
                (fields.len(), &p.elems)
            }
            (Pat::Struct(p), ty) if self.record_pattern(&p.path, ty)? => {
                let Some((fields, true)) = self.defs.record_fields(ty) else {
                    return Err("expected a named record pattern".into());
                };
                let mut seen = BTreeSet::new();
                let mut parts = vec![];
                for field in &p.fields {
                    let name = field.member.to_token_stream().to_string();
                    if !seen.insert(name.clone()) {
                        return Err(format!("duplicate field {name} in pattern"));
                    }
                    parts.push((&*field.pat, self.project(value.clone(), name)?));
                }
                if p.rest.is_none() {
                    count("record pattern", parts.len(), fields.len())?;
                }
                return Ok(parts);
            }
            _ => return Err("expected a variant binding or matching product pattern".into()),
        };
        let rest = items.iter().filter(|p| matches!(p, Pat::Rest(_))).count();
        if rest == 0 {
            count("product pattern", items.len(), n)?;
        }
        if rest > 1 || items.len() - rest > n {
            return Err("invalid rest in product pattern".into());
        }
        let mut i = 0;
        let mut parts = vec![];
        for p in items {
            if matches!(p, Pat::Rest(_)) {
                i += n - (items.len() - 1);
                continue;
            }
            let field = if matches!(value.ty, Ty::Array(..)) {
                arrays::item(value.clone(), Expr::literal(Ty::U32, i))
            } else {
                self.project(value.clone(), i.to_string())?
            };
            parts.push((p, field));
            i += 1;
        }
        Ok(parts)
    }

    // Irrefutable let bindings snapshot the initializer before introducing
    // any names. A nested pattern shares the outer duplicate-name check.
    pub(in crate::soroban::frontend) fn bind_record(
        &mut self,
        pat: &Pat,
        value: Expr,
        code: &mut Code,
        names: &mut BTreeSet<String>,
    ) -> Res<()> {
        for (p, field) in self.parts(&value, pat)? {
            match p {
                Pat::Wild(_) => {}
                Pat::Ident(id) if id.by_ref.is_none() && id.subpat.is_none() => {
                    if !names.insert(id.ident.to_string()) {
                        return Err(format!("duplicate binding {}", id.ident));
                    }
                    self.bind_value(p, field, code)?;
                }
                Pat::Struct(_) | Pat::TupleStruct(_) | Pat::Tuple(_) | Pat::Slice(_) => {
                    self.bind_record(p, field, code, names)?;
                }
                _ => return Err("expected an irrefutable record binding".into()),
            }
        }
        Ok(())
    }

    pub(super) fn product_pattern(
        &mut self,
        value: &Expr,
        pat: &Pat,
        prefix: &mut Code,
        base: u32,
    ) -> Res<(Pattern, Expr)> {
        let mut test = None;
        for (p, v) in self.parts(value, pat)? {
            let (inner, check) = self.arm(&v, p, prefix, base)?;
            if !inner.is_empty() {
                test = Some(match test {
                    Some(previous) => then(previous, check),
                    None => check,
                });
            }
        }
        Ok(match test {
            Some(test) => (vec![Case::Partial(pat.to_token_stream().to_string())], test),
            None => (vec![], flag(true)),
        })
    }
}
