//! Preserve both the collection's parameters and the distinct method
//! parameter on Vec, Map and Bytes constructors. Inspect the argument's
//! shape without emitting it. Normal lowering evaluates it exactly once.
use super::*;
use syn::{GenericArgument, PathArguments, Type};

fn parameter(args: &PathArguments) -> Res<&GenericArgument> {
    match args {
        PathArguments::AngleBracketed(g) if g.args.len() == 1 => Ok(&g.args[0]),
        _ => Err("the SDK constructor takes one method parameter".into()),
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn array_argument(&self, value: &E, bytes: bool) -> Res<u32> {
        let (inner, _) = events::operand(value);
        let literal = matches!(
            inner,
            E::Lit(syn::ExprLit {
                lit: syn::Lit::ByteStr(_),
                ..
            })
        );
        if bytes != (literal || self.reference_depth(value) != 0) {
            return Err("Bytes and BytesN borrow an array. Vec and Map take it by value".into());
        }
        match inner {
            E::Array(a) => Ok(a.elems.len() as u32),
            E::Repeat(r) => unsigned(&r.len),
            E::Lit(syn::ExprLit {
                lit: syn::Lit::ByteStr(s),
                ..
            }) => Ok(s.value().len() as u32),
            _ => self
                .trait_receiver(inner)
                .and_then(|t| t.array().map(|(_, n)| n))
                .ok_or_else(|| "this call requires a fixed array. Bind it before the call".into()),
        }
    }

    // I in Vec::from_iter::<I> is the source collection, not Vec's
    // element type. Reuse the normal collector, including its loop guard
    // and lazy conversion of foreign vector elements.
    fn iterator_parameter(&self, args: &PathArguments, source: &E) -> Res<Option<Ty>> {
        if args.is_none() {
            return Ok(None);
        }
        let GenericArgument::Type(t) = parameter(args)? else {
            return Err("Vec::from_iter takes an iterator type".into());
        };
        if matches!(t, Type::Infer(_)) {
            return Ok(None);
        }
        let ty = self.defs.names.parse(t)?;
        let actual = self.trait_receiver(source);
        // Array locals keep Rust tags until the collection consumes
        // them. Compare the declared iterator at that same local type.
        // The Vec element below still uses the public SDK type.
        let matched = self.reference_depth(source) == 0
            && actual.as_ref().is_some_and(|t| {
                *t == ty || matches!(ty, Ty::Array(..)) && *t == ty.clone().local(self.defs)
            });
        match ty {
            Ty::Array(item, n)
                if matched || (actual.is_none() && self.array_argument(source, false)? == n) =>
            {
                Ok(Some(Ty::Vec(item)))
            }
            Ty::Vec(_) if matched => Ok(Some(ty)),
            _ => Err("Vec::from_iter needs a matching IntoIterator type".into()),
        }
    }

    pub(super) fn collection_constructor(
        &mut self,
        c: &syn::ExprCall,
        path: &syn::ExprPath,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let parts = &path.path.segments;
        let op = parts.last().unwrap();
        let name = op.ident.to_string();
        if !matches!(
            name.as_str(),
            "new" | "from_array" | "from_slice" | "from_iter"
        ) {
            return Ok(None);
        }
        let ty = match &path.qself {
            Some(q) if q.position == 0 && parts.len() == 1 => (*q.ty).clone(),
            None if parts.len() == 2 => owner(&path.path),
            _ => return Ok(None),
        };
        let first = match &ty {
            Type::Path(p) if p.qself.is_none() && p.path.segments.len() == 1 => &p.path.segments[0],
            _ => return Ok(None),
        };
        let owner = first.ident.to_string();
        let alias = self.defs.names.aliases.contains_key(&owner)
            || self.defs.names.parameterized.contains_key(&owner);
        let qualified = path.qself.is_some() || !op.arguments.is_none();
        if self.defs.types.contains_key(&owner)
            || (!alias && !matches!(owner.as_str(), "Vec" | "Map" | "Bytes" | "BytesN"))
            || (!qualified && !alias && first.arguments.is_none())
        {
            return Ok(None);
        }
        let target = if alias || !first.arguments.is_none() {
            let target = self.defs.names.parse(&ty)?;
            target.valid(self.defs)?;
            self.defs.collection_safe(&target)?;
            Some(target)
        } else {
            None
        };
        let collection = match &target {
            Some(Ty::Vec(_)) => "Vec",
            Some(Ty::Map(..)) => "Map",
            Some(Ty::BytesN(_)) => "BytesN",
            Some(Ty::Bytes) => "Bytes",
            None => owner.as_str(),
            _ => return Err("expected an SDK collection type".into()),
        };
        if matches!(
            (collection, name.as_str()),
            ("Map" | "Bytes" | "BytesN", "from_iter")
                | ("Map" | "BytesN", "from_slice")
                | ("BytesN", "new")
        ) {
            return Ok(None);
        }
        let args = &op.arguments;
        let id = format!("{collection}::{name}");
        if qualified {
            count(&id, c.args.len(), if name == "new" { 1 } else { 2 })?;
            self.service_receiver("Env", &c.args[0])?;
            if name == "from_slice" {
                let arg = &c.args[1];
                if self.reference_depth(arg) == 0
                    && (matches!(borrows::strip(arg), E::Array(_) | E::Repeat(_))
                        || matches!(self.trait_receiver(arg), Some(Ty::Array(..))))
                {
                    return Err(format!("{id} requires a shared slice. Borrow the array"));
                }
            }
        }
        let expected = target.as_ref().or(hint);
        if name == "from_iter" {
            count(&id, c.args.len(), 2)?;
            self.require_env(c.args.first())?;
            let source = &c.args[1];
            let item_type = self.iterator_parameter(args, source)?;
            let value = self.sdk_collect(
                None,
                item_type.as_ref().or(expected),
                source,
                expr::loop_bound(&c.attrs)?,
            )?;
            return match target {
                Some(ref ty) => value.expect(ty).map(Some),
                None => Ok(Some(value)),
            };
        }
        if name == "from_array" && qualified {
            let n = self.array_argument(&c.args[1], matches!(collection, "Bytes" | "BytesN"))?;
            if !args.is_none() {
                if collection == "BytesN" {
                    return Err("put the array length on BytesN, not on from_array".into());
                }
                match parameter(args)? {
                    GenericArgument::Const(value) if unsigned(value)? == n => (),
                    GenericArgument::Type(Type::Infer(_)) => (),
                    _ => return Err(format!("{id} needs a matching array length of {n}")),
                }
            }
        } else if !args.is_none() {
            return Err(format!("{id} takes no method parameters"));
        }
        let value = self.call(&id, c.args.iter().collect(), expected)?;
        match target {
            Some(ref ty) => value.expect(ty).map(Some),
            None => Ok(Some(value)),
        }
    }
}
