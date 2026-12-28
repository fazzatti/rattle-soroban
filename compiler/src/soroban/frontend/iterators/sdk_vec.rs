//! SDK Vec::from_iter builds a new vector with Extend. The SDK decodes
//! entries lazily. Never replace iteration over a foreign Vec with append,
//! which would accept malformed entries without attempting conversion.
use super::*;
use calls::host_expr;

fn check_source(destination: Option<u32>, code: &[Step]) -> Res<()> {
    if destination.is_some_and(|slot| assignment::writes_local(code, slot)) {
        return Err("cannot overwrite the destination while preparing its extension".into());
    }
    Ok(())
}

impl Scope<'_> {
    pub(in super::super) fn sdk_vec_call(
        &mut self,
        call: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let E::Path(p) = call.func.as_ref() else {
            return Ok(None);
        };
        let parts = &p.path.segments;
        let method = parts.last().unwrap();
        if !method.arguments.is_none() || (method.ident != "from_iter" && method.ident != "extend")
        {
            return Ok(None);
        }
        let qualifier = match parts.len() {
            2 => &parts[0],
            4 if (parts[0].ident == "core" || parts[0].ident == "std")
                && parts[1].ident == "iter"
                && parts[2].ident == "Extend" =>
            {
                &parts[2]
            }
            _ => return Ok(None),
        };
        let is_trait = qualifier.ident == "Extend" && method.ident == "extend";
        if p.qself.is_some() && !is_trait {
            return Ok(None);
        }
        let explicit = if is_trait {
            if let syn::PathArguments::AngleBracketed(g) = &qualifier.arguments {
                let [syn::GenericArgument::Type(t)] = g.args.iter().collect::<Vec<_>>()[..] else {
                    return Err("Extend takes one item type".into());
                };
                let item = self.local_type(t)?;
                Some(Ty::Vec(Box::new(self.collection_type(&item))))
            } else {
                None
            }
        } else if qualifier.ident == "Vec" && qualifier.arguments.is_none() {
            None
        } else if qualifier.ident == "Vec"
            || self
                .defs
                .names
                .aliases
                .contains_key(&qualifier.ident.to_string())
        {
            let ty = self.defs.names.parse(&conversions::owner(&p.path))?;
            if !matches!(ty, Ty::Vec(_)) {
                return Ok(None);
            }
            Some(ty)
        } else {
            return Ok(None);
        };
        if let Some(ty) = &explicit {
            ty.valid(self.defs)?;
            self.defs.collection_safe(ty)?;
        }
        count(&method.ident.to_string(), call.args.len(), 2)?;
        let owner = &call.args[0];
        let source = &call.args[1];
        if method.ident == "from_iter" {
            self.require_env(Some(owner))?;
            let target = explicit
                .as_ref()
                .or(hint)
                .filter(|t| matches!(t, Ty::Vec(_)));
            return self
                .sdk_collect(None, target, source, loop_bound(&call.attrs)?)
                .map(Some);
        }

        let Some(target @ Ty::Vec(_)) = self.receiver_type(owner) else {
            return Ok(None);
        };
        if explicit.is_some_and(|t| t != target)
            || p.qself
                .as_ref()
                .map(|q| self.local_type(&q.ty))
                .transpose()?
                .is_some_and(|t| t != target)
        {
            return Err("extend type does not match the destination vector".into());
        }
        let reference = borrows::strip(owner);
        if !matches!(reference, E::Reference(r) if r.mutability.is_some())
            && !self
                .writable(reference)
                .is_ok_and(|i| self.aliases.contains_key(&i))
        {
            return Err("Extend::extend needs a mutable reference to the destination".into());
        }
        let mut m: MethodCall = syn::parse_quote!((#owner).extend(#source));
        m.attrs.clone_from(&call.attrs);
        self.mutate(&m, mutation::Use::Value)
    }

    pub(in super::super) fn sdk_collect(
        &mut self,
        destination: Option<u32>,
        target: Option<&Ty>,
        source: &E,
        limit: Option<u32>,
    ) -> Res<Expr> {
        let source = strip_parens(source);
        let element = match target {
            Some(Ty::Vec(t)) => Some(t.as_ref()),
            _ => None,
        };
        // A Rust array evaluates eagerly. After that snapshot the SDK
        // pushes each item separately, including for arrays longer than 64.
        let width = match source {
            E::Array(a) => Some(a.elems.len() as u32),
            E::Repeat(r) => Some(unsigned(&r.len)?),
            E::Path(_) if self.reference_depth(source) == 0 => self
                .receiver_type(source)
                .and_then(|t| t.array().map(|(_, n)| n)),
            _ => None,
        };
        if let Some(n) = width {
            let push = Some(collections::Push { destination, limit });
            let values = if let E::Array(a) = source {
                self.vector_literal(a.elems.iter().collect(), target, push)?
            } else if let E::Repeat(r) = source {
                self.vector_repeat(r, target, push)?
            } else {
                // A named array already has its Rust element type. Apply
                // the SDK target only after serializing the elements.
                let array = self.expr(source, None)?;
                self.sdk_array_values(array, push)?
            };
            let mut values = match target {
                Some(t) => values.expect(t)?,
                None => values,
            };
            self.defs.collection_safe(&values.ty)?;
            check_source(destination, &values.code)?;
            if limit.is_some_and(|bound| n > bound) {
                // The eager operands and all permitted pushes precede
                // this failed bound check. No later converter can run.
                slices::require(&mut values.code, Expr::literal(Ty::Bool, 0));
            }
            let Some(index) = destination else {
                return Ok(values);
            };
            let mut code = values.expect(&self.get(index).ty)?.code;
            code.push(Step::Set(index));
            return Ok(pattern::append(code, Expr::void()));
        }

        // A range endpoint or a cloned snapshot can read the receiver
        // before the exclusive borrow. A live iterator cannot do so.
        let borrow = destination.filter(|_| {
            !matches!(source, E::Range(_))
                && !matches!(source, E::MethodCall(m) if m.method == "clone")
        });
        if let Some(slot) = borrow {
            self.loaned.insert(slot);
        }
        let mut walk = if let E::Range(range) = source {
            let mut init = vec![];
            let hint = element.or_else(|| {
                matches!((&range.start, &range.end), (Some(a), Some(b)) if expr::bare(a) && expr::bare(b))
                    .then_some(&Ty::I32)
            });
            spans::Input::Literal(range)
                .capture(self, hint, Access::Take, &mut init)?
                .walk(self, limit, false, init)?
        } else {
            Pipeline::parse(self, source)
                .unwrap_or(Pipeline {
                    source,
                    fallible: false,
                    by_ref: None,
                    adapters: vec![],
                })
                .start(self, limit, false, None)?
        };
        if let Some(slot) = borrow {
            self.loaned.remove(&slot);
        }
        check_source(destination, &walk.init)?;
        let item = walk.item.take().unwrap();
        if walk.place.is_some() || walk.depth != 0 || self.pair_depths(&item).is_some() {
            return Err("SDK Vec requires owned iterator items. Use copied() or cloned()".into());
        }
        let wire = self.collection_type(&item.ty);
        let item = self.collection_word(item, &wire)?;
        let ty = Ty::Vec(Box::new(wire));
        self.defs.collection_safe(&ty)?;
        if target.is_some_and(|t| *t != ty) {
            return Err(format!(
                "SDK Vec iterator item type mismatch, got {:?}",
                item.ty
            ));
        }
        let (out, result) = if let Some(index) = destination {
            (
                Local {
                    index,
                    ty: ty.clone(),
                },
                Expr::void(),
            )
        } else {
            let out = Local::new(
                self,
                host_expr("vec_new", vec![], ty.clone()),
                &mut walk.init,
            );
            let result = out.get();
            (out, result)
        };
        let mut tail = out.set(host_expr("vec_push_back", vec![out.get(), item], ty));
        tail.extend(Expr::void().code);
        walk.finish(tail, result)
    }
}
