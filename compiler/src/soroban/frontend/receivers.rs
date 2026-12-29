//! Inherent methods dispatch by the receiver's concrete type. The call
//! shares ordinary helper checking, with a captured first argument for
//! dot syntax. Exclusive receivers retain an addressable caller place.
use super::*;
use borrows::{strip, Place};
use parse::receivers::{Method, Mode};
use quote::ToTokens;

impl<'a> Scope<'a> {
    // Identify a local place without evaluating an index or the argument
    // of a getter during overload resolution.
    pub(super) fn receiver_type(&self, expr: &E) -> Option<Ty> {
        if !self.guards.is_empty() {
            if let Some(ty) = self.guarded_receiver(expr) {
                return Some(ty);
            }
        }
        match strip(expr) {
            E::Path(_) => self
                .names
                .get(&path(strip(expr)).ok()?)
                .map(|&(i, _)| self.locals[i as usize].clone()),
            E::Field(f) => {
                let ty = self.receiver_type(&f.base)?;
                self.member_type(&ty, &f.member.to_token_stream().to_string())
            }
            E::Index(ix) if !matches!(strip(&ix.index), E::Range(_)) => Some(
                boxed::target(&self.receiver_type(&ix.expr)?)
                    .sequence()?
                    .0
                    .clone(),
            ),
            E::Reference(r) => self.receiver_type(&r.expr),
            E::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => {
                match self.receiver_type(&u.expr)? {
                    Ty::Boxed(t) | Ty::Pinned(t)
                        if !matches!(strip(&u.expr), E::Reference(_))
                            && self.reference_depth(&u.expr) == 0 =>
                    {
                        Some(*t)
                    }
                    t => Some(t),
                }
            }
            E::MethodCall(m) => self.borrowed_type(m),
            _ => None,
        }
    }

    // Distinguish aliases produced by accessors from owned temporaries.
    // In particular, x.as_mut().unwrap().field retains x as its owner.
    fn borrowed_type(&self, m: &syn::ExprMethodCall) -> Option<Ty> {
        if let Some(t) = self.pin_getter_type(m) {
            return Some(t);
        }
        if let Some(t) = self.box_view(m) {
            return Some(t);
        }
        if let Some(t) = self.entry_value_type(m) {
            return Some(t);
        }
        let name = m.method.to_string();
        match name.as_str() {
            "insert" | "get_or_insert" | "get_or_insert_with" | "get_or_insert_default" => {
                let ty = self.receiver_type(&m.receiver)?;
                Some(outcomes::parts(&ty)?.0.clone())
            }
            "unwrap" | "expect" | "unwrap_err" | "expect_err" => {
                let E::MethodCall(source) = strip(&m.receiver) else {
                    return None;
                };
                let ty = self.receiver_type(&source.receiver)?;
                match source.method.to_string().as_str() {
                    "as_mut" | "as_ref" => {
                        let (ok, error) = outcomes::parts(&ty)?;
                        Some(if name.ends_with("_err") { error? } else { ok }.clone())
                    }
                    "get" | "get_mut" | "first" | "first_mut" | "last" | "last_mut" | "front"
                    | "front_mut" | "back" | "back_mut" => {
                        if let Ty::HeapMap(_, value) = ty {
                            return Some(*value);
                        }
                        let (element, n) = boxed::target(&ty).sequence()?;
                        if matches!(source.args.first(), Some(E::Range(_))) {
                            Some(Ty::Slice(Box::new(element.clone()), n))
                        } else {
                            Some(element.clone())
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub(super) fn entry_value_type(&self, m: &syn::ExprMethodCall) -> Option<Ty> {
        if m.method == "insert" {
            return self.saved_entry_value(&m.receiver, true);
        }
        if !matches!(
            m.method.to_string().as_str(),
            "or_insert"
                | "or_insert_with"
                | "or_insert_with_key"
                | "or_default"
                | "get_mut"
                | "into_mut"
        ) {
            return None;
        }
        let mut inner = strip(&m.receiver);
        while let E::MethodCall(call) = inner {
            match call.method.to_string().as_str() {
                "entry" | "first_entry" | "last_entry" => {
                    let slot = self.tree_slot(&call.receiver)?;
                    let Ty::HeapMap(_, value) = &self.locals[slot as usize] else {
                        return None;
                    };
                    return Some(*value.clone());
                }
                "and_modify" | "insert_entry" | "unwrap" | "expect" => {
                    inner = strip(&call.receiver)
                }
                _ => return None,
            }
        }
        self.saved_entry_value(inner, false)
    }

    pub(super) fn receiver_call(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let id = m.method.to_string();
        let Some(by_type) = self.defs.inherent.get(&id) else {
            return Ok(None);
        };
        let expr = strip(&m.receiver);
        // An SDK event may be a private struct literal. Resolve declared
        // Rust methods first, before considering #[contractevent] handles.
        let ty = match expr {
            E::Struct(_) if matches!(id.as_str(), "topics" | "data" | "publish") => {
                self.trait_receiver(expr)
            }
            _ => self.receiver_type(expr),
        };
        if let Some(ty) = ty {
            let Some(info) = boxed::target(&ty)
                .data_name()
                .and_then(|name| by_type.get(name))
            else {
                return Ok(None);
            };
            let (place, receiver) = if info.mode == Mode::Exclusive {
                let (place, value) = match expr {
                    E::Reference(r) if r.mutability.is_none() => {
                        return Err("cannot modify a shared receiver".into())
                    }
                    E::Reference(_) | E::MethodCall(_) | E::Try(_) => self.mutable_place(expr)?,
                    _ => self.mutable_place(&syn::parse_quote!(&mut #expr))?,
                };
                (Some(place), value)
            } else {
                (None, self.expr(expr, Some(&ty))?)
            };
            // A shared borrow of a local remains live while evaluating
            // the remaining arguments, even if a nested call is inlined.
            let shared = match (info.mode, receiver.code.as_slice()) {
                (Mode::Shared, [Step::Get(slot)]) => Some(*slot),
                _ => None,
            };
            if info.mode == Mode::Boxed && self.borrowed_box(expr) {
                return Err("cannot move a boxed receiver through a borrow".into());
            }
            let mut place = place;
            let mut owner = &receiver.ty;
            while let Ty::Boxed(t) | Ty::Pinned(t) = owner {
                place = place.map(|p| p.boxed(owner));
                owner = t;
            }
            let receiver = boxed::method_value(receiver, info.mode)?;
            let output = self.invoke_receiver(m, info, place, receiver, hint)?;
            if shared.is_some_and(|slot| assignment::writes_local(&output.code, slot)) {
                return Err("cannot modify a shared receiver in a method argument".into());
            }
            return Ok(Some(output));
        }
        if m.turbofish.is_some() && self.handle(expr).is_none() {
            let value = self.expr(expr, None)?;
            let info = boxed::target(&value.ty)
                .data_name()
                .and_then(|name| by_type.get(name))
                .ok_or_else(|| format!("no generic method {id} for {:?}", value.ty))?;
            return self.temporary_receiver(m, info, value, hint).map(Some);
        }
        Ok(None)
    }

    pub(super) fn temporary_receiver(
        &mut self,
        m: &syn::ExprMethodCall,
        info: &Method,
        value: Expr,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let value = boxed::method_value(value, info.mode)?;
        if info.mode == Mode::Exclusive {
            let mut code = vec![];
            let place = Place::whole(self.locals.len() as u32);
            let value = self.save(value, &mut code);
            let out = self.invoke_receiver(m, info, Some(place), value, hint)?;
            Ok(pattern::append(code, out))
        } else {
            self.invoke_receiver(m, info, None, value, hint)
        }
    }

    pub(super) fn value_method(&self, name: &str, value: &Expr) -> Option<&'a Method> {
        self.defs
            .inherent
            .get(name)?
            .get(boxed::target(&value.ty).data_name()?)
    }

    fn invoke_receiver(
        &mut self,
        m: &syn::ExprMethodCall,
        info: &Method,
        place: Option<Place>,
        value: Expr,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        if info.mode == Mode::Static {
            return Err(format!(
                "{} has no receiver. Use Type::{}(...)",
                m.method, m.method
            ));
        }
        self.check_extension_receiver(m, info, &value.ty)?;
        let key = &info.key;
        let mut args = m.args.iter().collect::<Args>();
        if self.defs.environments.contains_key(key) {
            self.require_env(args.first().copied())?;
            args.remove(0);
        }
        if self.defs.templates.contains_key(key) {
            use specialize::Input;
            let receiver = match place.as_ref() {
                Some(place) => Input::Receiver(place, &value),
                None => Input::Value(&value),
            };
            let mut inputs = vec![receiver];
            inputs.extend(args.into_iter().map(Input::Source));
            return self.generic_call(key, None, m.turbofish.as_ref(), &inputs, hint);
        }
        if m.turbofish.is_some() {
            return Err("use a concrete inherent method without type arguments".into());
        }
        if self.defs.helpers.contains_key(key) {
            return self.apply_helper(key, args, Some((place, value)));
        }
        let sig = &self.defs.functions[key];
        let args = self.rust_arguments(&m.method.to_string(), &args, &sig.args[1..])?;
        let mut code = self.coerce_presence(value, &sig.args[0].1)?.code;
        code.extend(args.into_iter().flat_map(|v| v.code));
        code.push(Step::Invoke(key.clone()));
        Ok(Expr {
            ty: sig.ret.clone(),
            code,
        })
    }

    pub(super) fn qualified_method<T>(&self, id: &str, args: &mut [T]) -> Res<Option<&'a str>> {
        if id
            .rsplit("::")
            .next()
            .unwrap()
            .starts_with(parse::receivers::PREFIX)
        {
            return Err("call an inherent method through its type or receiver".into());
        }
        let Some((target, method)) = id.split_once("::") else {
            return Ok(None);
        };
        let ty = self
            .defs
            .names
            .aliases
            .get(target)
            .map(|alias| self.defs.names.parse(alias))
            .transpose()?;
        let alias = self.defs.names.identity_alias(target);
        let target = ty
            .as_ref()
            .and_then(Ty::data_name)
            .or(alias.as_deref())
            .unwrap_or(target);
        let Some(info) = self.defs.inherent.get(method).and_then(|t| t.get(target)) else {
            return Ok(None);
        };
        if info.mode != Mode::Static && self.defs.environments.contains_key(&info.key) {
            if args.len() < 2 {
                return Err(format!("{id} expects its receiver followed by Env"));
            }
            args.swap(0, 1);
        }
        Ok(Some(&info.key))
    }
}
