//! SDK Option<Result<Val, E>> and Result<Option<Val>, E> each occupy
//! one Val. Encoding cannot validate E: even Ok(unknown_error) is a
//! successful insertion. A typed read performs the conversion later.
use super::*;

impl Scope<'_> {
    // Only the two shapes with an established SDK Val encoder participate.
    // Ordinary local Result values (conversion errors, search positions,
    // etc.) must still fail the normal wire checks.
    fn sparse_member(&self, ty: &Ty) -> Option<Ty> {
        if self.defs.contracts.is_empty() {
            return None;
        }
        match ty {
            Ty::Option(t) | Ty::LocalOption(t) => match &**t {
                Ty::Result(v, e) | Ty::LocalResult(v, e)
                    if **v == Ty::Val && e.contract_error(self.defs) =>
                {
                    Some(Ty::Option(Box::new(Ty::Result(v.clone(), e.clone()))))
                }
                _ => None,
            },
            Ty::Result(t, e)
                if e.contract_error(self.defs)
                    && matches!(&**t, Ty::Option(v) | Ty::LocalOption(v) if **v == Ty::Val) =>
            {
                Some(Ty::Result(
                    Box::new(Ty::Option(Box::new(Ty::Val))),
                    e.clone(),
                ))
            }
            _ => None,
        }
    }

    pub(in super::super) fn sparse_local(&self, ty: &Ty) -> Option<Ty> {
        self.sparse_member(ty).map(|wire| wire.local(self.defs))
    }

    pub(in super::super) fn collection_type(&self, ty: &Ty) -> Ty {
        self.sparse_member(ty)
            .unwrap_or_else(|| self.sdk_item_type(ty))
    }

    // Rust arrays keep their private words. A named array of (K, V)
    // passed to Map::from_array checks each member separately.
    pub(in super::super) fn array_item_guard(&self, ty: &Ty) -> Res<()> {
        if let Ty::Tuple(fields) = ty {
            return fields.iter().try_for_each(|t| self.array_item_guard(t));
        }
        self.collection_type(ty).general_value()
    }

    pub(in super::super) fn collection_hint(&self, ty: &Ty) -> Ty {
        if self.defs.guest_item(ty) {
            return ty.clone().local(self.defs);
        }
        self.sparse_local(ty).unwrap_or_else(|| ty.clone())
    }

    pub(in super::super) fn collection_word(&mut self, value: Expr, ty: &Ty) -> Res<Expr> {
        if self.defs.guest_item(ty) {
            self.defs.collection_encoder(ty)?;
            let item = self.coerce_presence(value, &ty.clone().local(self.defs))?;
            return self.convert_sdk(item, Ty::Val, false);
        }
        if let Some(local) = self.sparse_local(ty) {
            let item = self.coerce_presence(value, &local)?;
            self.convert_sdk(item, Ty::Val, false)
        } else {
            self.coerce_presence(value, ty)
        }
    }

    pub(in super::super) fn collection_arg(&mut self, arg: &E, ty: &Ty) -> Res<Expr> {
        let item = self.expr(arg, Some(&self.collection_hint(ty)))?;
        if self.defs.guest_item(ty) || self.sparse_local(ty).is_some() {
            self.collection_word(item, ty)
        } else {
            Ok(item)
        }
    }

    pub(in super::super) fn collection_args(
        &mut self,
        id: &str,
        args: &[&E],
        types: &[Ty],
    ) -> Res<Vec<Expr>> {
        // append takes the complete SDK vector. Only methods that take
        // one of its elements invoke that element's IntoVal conversion.
        if id == "append" {
            return self.many(id, args, types);
        }
        count(id, args.len(), types.len())?;
        if let [k, v] = types {
            if self.sparse_local(k).is_some() || self.defs.guest_item(k) {
                // Map::set takes both values before calling IntoVal. Even
                // a simple key may be reassigned in the value expression.
                let mut code = vec![];
                let key = self.expr(args[0], Some(&self.collection_hint(k)))?;
                let key = self.map_argument(key, &mut code);
                let value = self.expr(args[1], Some(&self.collection_hint(v)))?;
                let value = self.map_argument(value, &mut code);
                let key = self.collection_word(key, k)?;
                return Ok(vec![
                    pattern::append(code, key),
                    self.collection_word(value, v)?,
                ]);
            }
        }
        args.iter()
            .zip(types)
            .map(|(arg, t)| self.collection_arg(arg, t))
            .collect()
    }
}
