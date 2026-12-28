//! Match a private sum by its numeric tag. The enclosing branch selects
//! its payload before executing any of the payload's field projections.
use super::super::enums::{field, Case as LocalCase};
use super::*;
use parse::enums::Shape;
use views::View;

#[derive(Clone, Copy)]
pub(super) struct Access<'e> {
    pub source: &'e E,
    pub mode: View,
    pub alternatives: bool,
}

fn fields<'p>(case: &LocalCase<'_>, pat: &'p Pat) -> Res<Vec<(usize, &'p Pat)>> {
    let fields = &case.variant.fields;
    let mut selected = vec![];
    match (case.variant.shape, pat) {
        (Shape::Unit, Pat::Path(_)) => {}
        (Shape::Tuple, Pat::TupleStruct(tuple)) => {
            let rest = tuple
                .elems
                .iter()
                .filter(|p| matches!(p, Pat::Rest(_)))
                .count();
            if rest == 0 {
                count("variant pattern", tuple.elems.len(), fields.len())?;
            }
            if rest > 1 || tuple.elems.len() - rest > fields.len() {
                return Err("invalid rest in variant pattern".into());
            }
            let mut index = 0;
            for pat in &tuple.elems {
                if matches!(pat, Pat::Rest(_)) {
                    index += fields.len() - (tuple.elems.len() - 1);
                } else {
                    selected.push((index, pat));
                    index += 1;
                }
            }
        }
        (Shape::Record, Pat::Struct(record)) => {
            let mut seen = BTreeSet::new();
            for field in &record.fields {
                let key = field.member.to_token_stream().to_string();
                let index = fields
                    .iter()
                    .position(|(id, _)| id == &key)
                    .ok_or_else(|| format!("unknown variant field {key}"))?;
                if !seen.insert(index) {
                    return Err(format!("duplicate variant field {key}"));
                }
                selected.push((index, &*field.pat));
            }
            if record.rest.is_none() {
                count("variant pattern", selected.len(), fields.len())?;
            }
        }
        _ => {
            return Err(format!(
                "use the declared pattern shape of {}::{}",
                case.owner, case.name
            ))
        }
    }
    Ok(selected)
}

impl Scope<'_> {
    pub(super) fn enum_arm(
        &mut self,
        value: &Expr,
        pat: &Pat,
        prefix: &mut Code,
        base: u32,
        access: Option<Access<'_>>,
    ) -> Res<Option<(Pattern, Expr)>> {
        if self.defs.enum_layout(&value.ty).is_none() {
            return Ok(None);
        }
        let owner = value.ty.data_name().unwrap();
        let path = match pat {
            Pat::Path(p) => &p.path,
            Pat::TupleStruct(p) => &p.path,
            Pat::Struct(p) => &p.path,
            _ => return Ok(None),
        };
        let id = path.to_token_stream().to_string().replace(' ', "");
        let case = self
            .pattern_case(path, &value.ty)?
            .ok_or_else(|| format!("expected a variant of {owner}, got {id}"))?;
        let tag = if case.layout.scalar {
            value.clone().array_view(Ty::U32)
        } else {
            Expr::call(Op::Field("0".into()), vec![value.clone()], Ty::U32)
        };
        let mut test = self.arithmetic("==", tag, Expr::literal(Ty::U32, case.variant.tag))?;
        let key = format!("{owner}::{}", case.name);
        let mut path = vec![Case::Variant(key, case.layout.cases.len())];
        let mut constrained = false;
        let mut loans = vec![];
        for (index, child) in fields(&case, pat)? {
            let payload = field(value, index, &case.variant.fields[index].1);
            let (binding, view) = self.enum_binding(child, access)?;
            let start = self.locals.len() as u32;
            let (nested, check) = self.arm(&payload, &binding, prefix, base)?;
            if !nested.is_empty() {
                test = then(test, check);
                if case.variant.fields.len() == 1 {
                    path.extend(nested);
                } else {
                    constrained = true;
                }
            }
            if !matches!(view, View::Owned) {
                for (name, (slot, mutable)) in &mut self.names {
                    if *slot < start {
                        continue;
                    }
                    self.references.insert(*slot, 1);
                    if let View::Exclusive(owner_slot) = view {
                        if !matches!(binding,Pat::Ident(ref p) if p.subpat.is_none() && p.ident == name)
                        {
                            return Err(
                                "bind a mutable variant field before destructuring it".into()
                            );
                        }
                        if access.is_some_and(|a| a.alternatives) {
                            return Err(
                                "split alternative mutable bindings into separate arms".into()
                            );
                        }
                        *mutable = true;
                        loans.push(owner_slot);
                        self.aliases.insert(
                            *slot,
                            borrows::Place::variant(owner_slot, case.name.into(), index),
                        );
                    }
                }
            }
        }
        self.loaned.extend(loans);
        if constrained {
            path.push(Case::Partial(pat.to_token_stream().to_string()));
        }
        Ok(Some((path, test)))
    }

    fn enum_binding(&self, child: &Pat, access: Option<Access<'_>>) -> Res<(Pat, View)> {
        let mut view = access.map_or(View::Owned, |a| a.mode);
        let mut pat = child.clone();
        if let Pat::Ident(id) = &mut pat {
            if id.by_ref.take().is_some() {
                let Some(Access {
                    source,
                    mode: View::Owned,
                    ..
                }) = access
                else {
                    return Err("use ref on an owned enum field".into());
                };
                view = if id.mutability.take().is_some() {
                    if self.spec {
                        return Err("mutable views belong in the contract body".into());
                    }
                    View::Exclusive(self.pattern_slot(source)?)
                } else {
                    View::Shared
                };
            } else if id.mutability.is_some() && !matches!(view, View::Owned) {
                return Err("omit mut on a borrowed variant binding".into());
            }
        }
        if let Pat::Reference(r) = pat {
            if r.mutability.is_some() || !matches!(view, View::Shared) {
                return Err("a shared field pattern requires a shared enum".into());
            }
            return Ok((*r.pat, View::Owned));
        }
        Ok((pat, view))
    }
}
