//! Local Option and Result values whose variants cannot be distinguished
//! by the Soroban void/error tags use a pair of (discriminant, payload).
//! Only the active arm may read a payload with its declared type.
use super::*;
use expr::select;
mod items;

pub(super) fn packed(ty: &Ty) -> bool {
    matches!(ty, Ty::LocalOption(_) | Ty::LocalResult(..))
}

pub(super) fn parts(ty: &Ty) -> Option<(&Ty, Option<&Ty>)> {
    match ty {
        Ty::Option(t) | Ty::LocalOption(t) => Some((t, None)),
        Ty::Result(t, e) | Ty::LocalResult(t, e) => Some((t, Some(e))),
        _ => None,
    }
}

pub(super) fn present(value: &Expr) -> Expr {
    if packed(&value.ty) {
        fallible::status(value)
    } else {
        Expr::call(Op::IsSome, vec![value.clone()], Ty::Bool)
    }
}

// Only for an already selected success arm.
pub(super) fn get(value: &Expr, ty: &Ty) -> Expr {
    if packed(&value.ty) {
        fallible::payload(value, ty)
    } else {
        Expr::call(Op::Unwrap, vec![value.clone()], ty.clone())
    }
}

pub(super) fn error(value: &Expr, ty: &Ty) -> Expr {
    if packed(&value.ty) {
        if *ty == Ty::OpaqueError {
            Expr::void()
        } else {
            fallible::payload(value, ty)
        }
    } else {
        Expr::call(Op::UnwrapError, vec![value.clone()], ty.clone())
    }
}

fn pair(success: bool, payload: Expr, target: &Ty) -> Expr {
    Expr::call(
        Op::Pack(vec![]),
        vec![Expr::literal(Ty::Bool, u8::from(success)), payload],
        target.clone(),
    )
}

pub(super) fn wrap(v: Expr, target: &Ty) -> Expr {
    if packed(target) {
        pair(true, v, target)
    } else {
        Expr::call(Op::Wrap, vec![v], target.clone())
    }
}

// Both the expected type of a local and a later match arm can supply
// this context. Report the same type mismatch in either direction.
pub(super) fn inferred_none(hint: Option<&Ty>) -> Res<Expr> {
    match hint {
        Some(t @ (Ty::Option(_) | Ty::LocalOption(_))) => Ok(absent(None, t)),
        _ => Err("None needs an Option type from another arm or an annotation".into()),
    }
}

pub(super) fn absent(error: Option<Expr>, target: &Ty) -> Expr {
    if packed(target) {
        pair(false, error.unwrap_or_else(Expr::void), target)
    } else if let Some(e) = error {
        Expr::call(Op::Failure, vec![e], target.clone())
    } else {
        Expr::literal(target.clone(), 0)
    }
}

impl Scope<'_> {
    // Result<Option<Val>, E> uses the very same sparse wire word as
    // Result<Val, E>. The intermediate Option must keep Some(Void)
    // distinct from None until the SDK conversion actually takes place.
    pub(super) fn optional_reply(&self, local: &Ty) -> Option<Ty> {
        let Ty::Result(ok, err) = local else {
            return None;
        };
        if !matches!(&**ok, Ty::LocalOption(inner) if **inner == Ty::Val) {
            return None;
        }
        let wire = Ty::Result(Box::new(Ty::Val), err.clone());
        self.defs.forwards_val(&wire).then_some(wire)
    }

    pub(super) fn convert_optional_reply(&mut self, value: Expr, target: &Ty) -> Res<Expr> {
        let mut code = vec![];
        let item = self.save(value, &mut code);
        let (from, err) = parts(&item.ty).unwrap();
        let (to, _) = parts(target).unwrap();
        // Read the inner payload only on the outer Ok branch. SDK
        // Result tests the full Error first, then Option tests Void.
        let mut success = vec![];
        let payload = self.save(get(&item, from), &mut success);
        let converted = if *to == Ty::Val {
            select(
                present(&payload),
                get(&payload, to),
                Expr::void().expect(to)?,
            )
        } else {
            let void = Expr::call(Op::IsVal(None), vec![payload.clone()], Ty::Bool);
            select(void, absent(None, to), wrap(payload, to))
        };
        let yes = pattern::append(success, wrap(converted, target));
        let no = absent(Some(error(&item, err.unwrap())), target);
        Ok(pattern::append(code, select(present(&item), yes, no)))
    }

    // A local tag is meaningful only until the SDK serializes the value.
    pub(super) fn wire_shape(&self, ty: &Ty) -> Option<Ty> {
        match ty {
            Ty::LocalOption(t) if **t == Ty::Val => Some(Ty::Option(t.clone())),
            Ty::LocalResult(t, e) if **t == Ty::Val && e.contract_error(self.defs) => {
                Some(Ty::Result(t.clone(), e.clone()))
            }
            Ty::Tuple(fields) if !self.defs.contracts.is_empty() => {
                let wire = Ty::Tuple(fields.iter().map(|t| self.sdk_item_type(t)).collect());
                (wire != *ty).then_some(wire)
            }
            _ => self.defs.record_shape(ty, false),
        }
    }

    pub(super) fn wire_value(&mut self, value: Expr) -> Res<Expr> {
        if let Some(wire) = self.wire_shape(&value.ty) {
            self.coerce_presence(value, &wire)
        } else {
            Ok(value)
        }
    }

    // Preserve the SDK's wire Option when a private lookup reaches an
    // ABI boundary, and recover a local pair when a named wire argument
    // is copied into a Rust Option. Never re-evaluate the lookup.
    pub(super) fn coerce_presence(&mut self, value: Expr, expected: &Ty) -> Res<Expr> {
        self.coerce_at(value, expected, 0, &mut 16_384)
    }

    fn coerce_at(&mut self, value: Expr, expected: &Ty, depth: u32, budget: &mut u32) -> Res<Expr> {
        // A named type can appear several times in a larger product.
        // Bound expansion, including direct and indirect recursive layouts.
        if depth >= 64 || *budget == 0 {
            return Err("recursive or excessively large SDK record conversion".into());
        }
        *budget -= 1;
        match (&value.ty, expected) {
            (Ty::LocalOption(a), Ty::Option(b)) | (Ty::Option(a), Ty::LocalOption(b))
                if a == b && matches!(**b, Ty::Val | Ty::Result(..)) =>
            {
                let mut code = vec![];
                let item = self.save(value, &mut code);
                let some = wrap(get(&item, b), expected);
                let converted = select(present(&item), some, absent(None, expected));
                Ok(pattern::append(code, converted))
            }
            (Ty::LocalResult(a, e), Ty::Result(b, f))
            | (Ty::Result(a, e), Ty::LocalResult(b, f))
                if a == b && **b == Ty::Val && e == f =>
            {
                let mut code = vec![];
                let item = self.save(value, &mut code);
                let ok = wrap(get(&item, b), expected);
                let failed = absent(Some(error(&item, f)), expected);
                Ok(pattern::append(code, select(present(&item), ok, failed)))
            }
            (Ty::Option(_), Ty::Option(_))
            | (Ty::LocalOption(_), Ty::Option(_))
            | (Ty::Result(..), Ty::Result(..))
            | (Ty::LocalOption(_), Ty::LocalOption(_))
            | (Ty::LocalResult(..), Ty::LocalResult(..))
                if self.defs.record_shape(&value.ty, true).as_ref() == Some(expected)
                    || self.defs.record_shape(&value.ty, false).as_ref() == Some(expected)
                    || (value.ty != *expected
                        && self.sparse_local(&value.ty).as_ref() == Some(expected))
                    // A checked lookup has an independent outer bit.
                    // Recalculate its carrier after decoding the inner
                    // sparse word. An existing Void is still a hit.
                    || matches!(&value.ty, Ty::LocalOption(t)
                        if self.sparse_local(t).is_some_and(|item| item != **t && item.optional() == *expected)) =>
            {
                // A checked storage read adds an independent Option around
                // the record. Decode only a present value. The same rule
                // keeps a private Result<Record, E> failure unchanged.
                let mut code = vec![];
                let item = self.save(value, &mut code);
                let (from, err) = parts(&item.ty).unwrap();
                let (to, _) = parts(expected).unwrap();
                let payload = self.coerce_at(get(&item, from), to, depth + 1, budget)?;
                let yes = wrap(payload, expected);
                let no = absent(err.map(|e| error(&item, e)), expected);
                Ok(pattern::append(code, select(present(&item), yes, no)))
            }
            (Ty::Tuple(_), Ty::Tuple(fields))
                if value.ty != *expected
                    && (self.sdk_item_type(&value.ty) == *expected
                        || self.sdk_item_type(expected) == value.ty) =>
            {
                // Normalize only an exact private/wire pair. In particular,
                // this must never retype an unrelated tuple or opaque error.
                let mut code = vec![];
                let tuple = self.save(value, &mut code);
                let mut items = vec![];
                for (i, field) in fields.iter().enumerate() {
                    let item = self.project(tuple.clone(), i.to_string())?;
                    items.push(self.coerce_at(item, field, depth + 1, budget)?);
                }
                Ok(pattern::append(
                    code,
                    Expr::call(Op::Pack(vec![]), items, expected.clone()),
                ))
            }
            (Ty::LocalRecord(a), Ty::Named(b)) | (Ty::Named(a), Ty::LocalRecord(b))
                if a == b && self.defs.tagged_record(a) =>
            {
                // Evaluate the record once even when more than one field
                // contains an independently tagged value.
                let mut code = vec![];
                let item = self.save(value, &mut code);
                if let Data::Union(cases) = &self.defs.types[b] {
                    // Every wire input was already checked against the
                    // nonempty set of cases. A local value was constructed
                    // from one of them. Rebuild only the active payload.
                    let mut selected = None;
                    for (case, fields) in cases {
                        let mut args = vec![];
                        for (v, t) in self.union_fields(&item, fields).into_iter().zip(fields) {
                            let to = self.defs.record_member(expected, t);
                            args.push(self.coerce_at(v, &to, depth + 1, budget)?);
                        }
                        let arm = Expr::call(Op::Variant(case.clone()), args, expected.clone());
                        selected = Some(match selected {
                            Some(no) => select(self.union_case(&item, case)?, arm, no),
                            None => arm,
                        });
                    }
                    return Ok(pattern::append(code, selected.unwrap()));
                }
                let (layout, named) = self.defs.record_fields(expected).unwrap();
                let mut fields = vec![];
                let mut names = vec![];
                for (name, t) in layout.iter() {
                    let v = self.project(item.clone(), name.clone())?;
                    fields.push(self.coerce_at(v, t, depth + 1, budget)?);
                    if named {
                        names.push(name.clone());
                    }
                }
                Ok(pattern::append(
                    code,
                    Expr::call(Op::Pack(names), fields, expected.clone()),
                ))
            }
            _ => value.expect(expected),
        }
    }

    pub(super) fn nested_outcome(&mut self, v: &Expr, op: &str) -> Res<Expr> {
        let (outer, err) = parts(&v.ty).unwrap();
        let Some((item, inner_err)) = parts(outer) else {
            return Err(format!("{op} needs a nested Option or Result"));
        };
        let mut code = vec![];
        let value = self.save(v.clone(), &mut code);
        let enabled = present(&value);
        let inside = get(&value, outer);
        let out = match op {
            "flatten" if err == inner_err => select(
                enabled,
                inside,
                absent(err.map(|e| error(&value, e)), outer),
            ),
            "flatten" => {
                return Err(
                    "flatten needs two Options or two Results with the same error type".into(),
                )
            }
            _ => {
                if err.is_some() == inner_err.is_some() {
                    return Err("transpose needs an Option of Result or a Result of Option".into());
                }
                let mut selected = vec![];
                let inner = self.save(inside, &mut selected);
                let new_inside = item.clone().outcome(err, self.defs);
                let new_outside = new_inside.clone().outcome(inner_err, self.defs);
                let yes = wrap(wrap(get(&inner, item), &new_inside), &new_outside);
                let no = absent(inner_err.map(|e| error(&inner, e)), &new_outside);
                let next = select(present(&inner), yes, no);
                let other = wrap(
                    absent(err.map(|e| error(&value, e)), &new_inside),
                    &new_outside,
                );
                select(enabled, pattern::append(selected, next), other)
            }
        };
        Ok(pattern::append(code, out))
    }

    pub(super) fn packed_method(&mut self, receiver: Expr, id: &str, args: Args) -> Res<Expr> {
        let mut code = vec![];
        let value = self.save(receiver, &mut code);
        let (ok, err) = parts(&value.ty).unwrap();
        let flag = present(&value);
        let out = match (id, args.as_slice()) {
            ("is_some", []) if err.is_none() => flag,
            ("is_ok", []) if err.is_some() => flag,
            ("is_err", []) | ("is_none", []) if (id == "is_err") == err.is_some() => {
                self.arithmetic("==", flag, Expr::literal(Ty::Bool, 0))?
            }
            ("unwrap", []) | ("unwrap_err", []) | ("expect", [_]) | ("expect_err", [_]) => {
                if let Some(msg) = args.first() {
                    combinators::explicit_message(msg)?
                }
                let failed = id.ends_with("_err");
                let v = if failed {
                    let err = err.ok_or("an Option has no error payload")?;
                    if *err == Ty::OpaqueError {
                        return Err("match Err(_) to handle a conversion error".into());
                    }
                    error(&value, err)
                } else {
                    get(&value, ok)
                };
                let guard =
                    self.arithmetic("==", flag, Expr::literal(Ty::Bool, u8::from(!failed)))?;
                code.extend(Expr::call(Op::Assert, vec![guard], Ty::Void).code);
                code.push(Step::Drop);
                v
            }
            ("unwrap_or_default", []) => {
                select(flag, get(&value, ok), self.defs.default_value(ok)?)
            }
            ("unwrap_or", [arg]) => {
                let fallback = self.expr(arg, Some(ok))?;
                let default = self.save(fallback, &mut code);
                select(flag, get(&value, ok), default)
            }
            _ => return Err(format!("unsupported operation {id} on a local SDK result")),
        };
        Ok(pattern::append(code, out))
    }
}

// The Rust prelude, the enum itself and the canonical core module can
// introduce a variant. Keep other modules out of this shortcut.
pub(super) fn variant(name: &str) -> Option<&'static str> {
    let name = name
        .strip_prefix("core::")
        .or_else(|| name.strip_prefix("std::"))
        .unwrap_or(name);
    match name {
        "Some" | "Option::Some" | "option::Option::Some" => Some("Some"),
        "None" | "Option::None" | "option::Option::None" => Some("None"),
        "Ok" | "Result::Ok" | "result::Result::Ok" => Some("Ok"),
        "Err" | "Result::Err" | "result::Result::Err" => Some("Err"),
        _ => None,
    }
}

impl Scope<'_> {
    pub(super) fn typed_variant(
        &mut self,
        expr: &E,
        input: Option<&syn::punctuated::Punctuated<E, syn::Token![,]>>,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let E::Path(p) = expr else { return Ok(None) };
        let segments = &p.path.segments;
        let mut typed = segments.iter().filter_map(|s| match &s.arguments {
            syn::PathArguments::AngleBracketed(params) => Some((s, params)),
            _ => None,
        });
        let first = typed.next();
        if first.is_none() && segments.len() <= 2 {
            return Ok(None);
        }
        let full = segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect::<Vec<_>>()
            .join("::");
        let Some(kind) = variant(&full) else {
            return Ok(None);
        };
        if p.qself.is_some() || (kind == "None") != input.is_none() {
            return Err("use None as a value and supply one argument to Some, Ok or Err".into());
        }
        let Some((segment, params)) = first else {
            return if let Some(args) = input {
                self.call(kind, args.iter().collect(), hint).map(Some)
            } else {
                inferred_none(hint).map(Some)
            };
        };
        if typed.next().is_some()
            || !matches!(
                segment.ident.to_string().as_str(),
                "Some" | "None" | "Ok" | "Err" | "Option" | "Result"
            )
        {
            return Err("provide type arguments on either the enum or the variant".into());
        }
        let result = matches!(kind, "Ok" | "Err");
        count(kind, params.args.len(), 1 + usize::from(result))?;
        let mut types = vec![];
        for arg in &params.args {
            let t = match arg {
                syn::GenericArgument::Type(syn::Type::Infer(_)) => None,
                syn::GenericArgument::Type(
                    ty @ (syn::Type::Reference(_) | syn::Type::Tuple(_)),
                ) if !result => {
                    Some(storage::input_annotation(ty, &self.defs.names, 0)?.local(self.defs))
                }
                syn::GenericArgument::Type(ty) => Some(self.local_type(ty)?),
                _ => return Err("use type parameters on an Option or Result constructor".into()),
            };
            types.push(t);
        }
        if let Some((ok, err)) = hint.and_then(parts).filter(|(_, e)| e.is_some() == result) {
            types[0].get_or_insert_with(|| ok.clone());
            if let Some(e) = err {
                types[1].get_or_insert_with(|| e.clone());
            }
        }
        let payload = if let Some(args) = input {
            count(kind, args.len(), 1)?;
            let index = usize::from(kind == "Err");
            let expected = types[index].as_ref();
            let v = if !result && expected.is_some_and(storage::borrowed) {
                self.sdk_value_input(&args[0], expected)?
            } else {
                self.expr(&args[0], expected)?
            };
            types[index] = Some(v.ty.clone());
            Some(v)
        } else {
            None
        };
        let types = types
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or("cannot infer the omitted variant type")?;
        let ty = types[0].clone().outcome(types.get(1), self.defs);
        ty.valid(self.defs)?;
        let value = match payload {
            Some(v) if kind != "Err" => wrap(v, &ty),
            other => absent(other, &ty),
        };
        Ok(Some(value))
    }
}
