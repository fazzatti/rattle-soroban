//! SDK collections carry host words. A private item's Rust representation
//! stays on the local side of the selected IntoVal and TryFromVal methods.
use super::*;

// env-common implements encoders for a composite in terms of the exact
// trait on its immediate field. An explicit IntoVal alone cannot make
// Option<T> serializable, and TryIntoVal alone cannot encode Result<T,E>.
#[derive(Clone, Copy)]
enum Encoding {
    Direct,
    Field,
    Success,
}

impl Defs {
    // Structural search only. In particular this never calls
    // composite_payload or guest_collection while descending into another
    // Vec or Map. Validation below makes a separate linear pass.
    pub(in crate::soroban::frontend) fn guest_item(&self, ty: &Ty) -> bool {
        if self.no_user_conversions() {
            return false;
        }
        match ty {
            // Check the entire instantiated owner. Packet<Val> need not
            // implement the same pair of conversions as Packet<u32>.
            Ty::LocalRecord(_) | Ty::LocalEnum(_) | Ty::GenericRecord(_) | Ty::GenericEnum(_) => {
                self.val_decoder(ty)
                    || self.val_encoder(ty)
                    || self.conversion(ty, &Ty::Val, "try_into_val").is_some()
            }
            Ty::Option(t)
            | Ty::LocalOption(t)
            | Ty::Vec(t)
            | Ty::Result(t, _)
            | Ty::LocalResult(t, _) => self.guest_item(t),
            Ty::Tuple(fields) => fields.iter().any(|t| self.guest_item(t)),
            Ty::Map(k, v) => self.guest_item(k) || self.guest_item(v),
            _ => false,
        }
    }

    fn private_member(&self, ty: &Ty, encoding: Encoding) -> Res<()> {
        match ty {
            Ty::LocalRecord(_) | Ty::LocalEnum(_) | Ty::GenericRecord(_) | Ty::GenericEnum(_) => {
                let (selector, required) = match encoding {
                    Encoding::Direct => ("into_val", "IntoVal"),
                    Encoding::Field => ("try_into_val", "TryIntoVal"),
                    Encoding::Success => ("try_from_val", "Val: TryFromVal<Env, T>"),
                };
                if self.val_decoder(ty) && self.conversion(ty, &Ty::Val, selector).is_some() {
                    return Ok(());
                }
                Err(format!(
                    "SDK collection item {ty:?} needs {required} and TryFromVal<Env, Val>"
                ))
            }
            Ty::Option(t) | Ty::LocalOption(t) => self.private_member(t, Encoding::Field),
            Ty::Tuple(fields) => fields
                .iter()
                .try_for_each(|t| self.private_member(t, Encoding::Field)),
            Ty::Result(t, err) | Ty::LocalResult(t, err) => {
                if !err.contract_error(self) {
                    return Err(
                        "an SDK collection Result needs a contract error or SDK Error".into(),
                    );
                }
                self.private_member(t, Encoding::Success)
            }
            Ty::Vec(t) => self.private_member(t, Encoding::Direct),
            Ty::Map(k, v) => {
                self.private_member(k, Encoding::Direct)?;
                self.private_member(v, Encoding::Direct)
            }
            _ => {
                ty.sdk_member()?;
                ty.general_value()
            }
        }
    }

    // Vec::new, Map::new and the normal typed APIs require both traits,
    // even for an empty constructor or a method that only writes.
    pub(in crate::soroban::frontend) fn collection_encoder(&self, ty: &Ty) -> Res<()> {
        if self.guest_item(ty) {
            return self.private_member(ty, Encoding::Direct);
        }
        ty.sdk_member()?;
        ty.general_value()
    }

    // This is an SDK constructor check. Do not use it for an ABI type.
    pub(in crate::soroban::frontend) fn collection_safe(&self, ty: &Ty) -> Res<()> {
        match ty {
            Ty::Vec(t) => self.collection_encoder(t),
            Ty::Map(k, v) => {
                self.collection_encoder(k)?;
                self.collection_encoder(v)
            }
            _ => ty.wire_safe(),
        }
    }

    // Only the outer object is converted. Validating a Vec/Map, looking up
    // a missing entry, or reading its length must not decode any member.
    pub(in crate::soroban) fn guest_collection(&self, ty: &Ty) -> Option<Ty> {
        let wire = match ty {
            Ty::Vec(t) if self.guest_item(t) => Ty::Vec(Box::new(Ty::Val)),
            Ty::Map(k, v) if self.guest_item(k) || self.guest_item(v) => {
                Ty::Map(Box::new(Ty::Val), Box::new(Ty::Val))
            }
            _ => return None,
        };
        self.collection_safe(ty).ok()?;
        Some(wire)
    }
}

impl Scope<'_> {
    // try_get maps an existing value to Ok(Some(item)), preserving the
    // actual associated error type. The caller emits Ok(None) separately
    // and places all the code below on the present branch.
    pub(in super::super) fn try_guest_value(
        &mut self,
        raw: Expr,
        ty: Ty,
        checked: bool,
    ) -> Res<Expr> {
        self.defs.collection_encoder(&ty)?;
        let reply = self.convert_sdk(raw, ty, true)?;
        if !checked {
            return Ok(reply);
        }
        let mut code = vec![];
        let reply = self.save(reply, &mut code);
        let (ty, error) = outcomes::parts(&reply.ty).unwrap();
        let optional = ty.clone().optional();
        let result = optional.clone().outcome(error, self.defs);
        let some = outcomes::wrap(outcomes::get(&reply, ty), &optional);
        let success = outcomes::wrap(some, &result);
        let failure = outcomes::absent(Some(outcomes::error(&reply, error.unwrap())), &result);
        Ok(pattern::append(
            code,
            expr::select(outcomes::present(&reply), success, failure),
        ))
    }

    // SDK MapTryIter fetches both words before it decodes the key.
    // A rejected key skips the value conversion. Either error becomes
    // ConversionError, independent of the two associated error types.
    pub(in super::super) fn try_guest_entry(
        &mut self,
        map: Expr,
        index: Expr,
        code: &mut Code,
        key: &Ty,
        value: &Ty,
    ) -> Res<Expr> {
        let k = self.save(
            host_expr("map_key_by_pos", vec![map.clone(), index.clone()], Ty::Val),
            code,
        );
        let v = self.save(host_expr("map_val_by_pos", vec![map, index], Ty::Val), code);
        let decoded = self.try_value(k, key.clone(), false)?;
        let k = self.save(decoded, code);
        let mut then = vec![];
        let decoded = self.try_value(v, value.clone(), false)?;
        let v = self.save(decoded, &mut then);
        let key = outcomes::parts(&k.ty).unwrap().0;
        let value = outcomes::parts(&v.ty).unwrap().0;
        let entry = Ty::Tuple(vec![key.clone(), value.clone()]);
        let result = Ty::LocalResult(
            Box::new(entry.clone()),
            Box::new(conversions::CONVERSION_ERROR),
        );
        let item = Expr::call(
            Op::Pack(vec![]),
            vec![outcomes::get(&k, key), outcomes::get(&v, value)],
            entry,
        );
        let success = outcomes::wrap(item, &result);
        let failure = outcomes::absent(None, &result);
        let value = expr::select(outcomes::present(&v), success, failure.clone());
        Ok(expr::select(
            outcomes::present(&k),
            pattern::append(then, value),
            failure,
        ))
    }

    // Pulling the next item invokes TryFromVal even if a later adapter
    // discards the value. A cursor clone only snapshots its input and index.
    pub(in super::super) fn iteration_item(
        &mut self,
        container: Expr,
        index: Expr,
        code: &mut Code,
    ) -> Res<Expr> {
        if self.defs.guest_collection(&container.ty).is_none() {
            return self.item(container, index);
        }
        let result = self.try_item(container, index, code)?;
        let item = self.method(result, "unwrap", vec![], None)?;
        Ok(self.save(item, code))
    }
}
