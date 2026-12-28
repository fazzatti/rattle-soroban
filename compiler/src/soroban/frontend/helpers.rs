//! Inline helpers that borrow mutable state or take SDK handles or hashes.
//! The caller supplies each argument in order. The body then sees only the
//! declared parameters and its own Env. A scoped exit, including ?, returns
//! locally while each write has already updated the caller's original place.
use super::*;

#[derive(Clone, Copy)]
enum Mode {
    Value(bool),
    Shared,
    Exclusive,
    Digest { shared: bool, mutable: bool },
}

pub(in crate::soroban) struct Helper {
    pub(in crate::soroban) signature: Signature,
    digest_result: bool,
    modes: Vec<Mode>,
    handles: BTreeMap<usize, (String, parse::SdkParameter)>,
    body: syn::Block,
}

impl Helper {
    pub(in crate::soroban) fn parse(
        f: &parse::Body,
        names: &types::Names,
        sdk: bool,
    ) -> Res<Option<Self>> {
        if f.public {
            return Ok(None);
        }
        let mut sig = f.sig.clone();
        let mut modes = Vec::new();
        for input in &mut sig.inputs {
            let syn::FnArg::Typed(arg) = input else {
                return Err("expected a named contract argument".into());
            };
            let mutable = matches!(&*arg.pat,syn::Pat::Ident(id) if id.mutability.is_some());
            let (ty, shared) = match &mut *arg.ty {
                syn::Type::Reference(r) if r.mutability.is_some() => {
                    // The shared-slice call path passes a read-only
                    // snapshot. It never provides mutable writeback.
                    if matches!(&*r.elem, syn::Type::Slice(_)) {
                        return Err("private helpers require a shared slice parameter &[T]".into());
                    }
                    r.mutability = None;
                    modes.push(Mode::Exclusive);
                    continue;
                }
                syn::Type::Reference(r) => (&mut *r.elem, true),
                t => (t, false),
            };
            if parse::digest_annotation(ty, names) {
                *ty = syn::parse_quote!(BytesN<32>);
                modes.push(Mode::Digest { shared, mutable });
            } else {
                modes.push(if shared {
                    Mode::Shared
                } else {
                    Mode::Value(mutable)
                });
            }
        }
        let digest_result =
            matches!(&sig.output, syn::ReturnType::Type(_,t) if parse::digest_annotation(t,names));
        if digest_result {
            sig.output = syn::parse_quote!(-> BytesN<32>);
        }
        if !digest_result
            && f.callbacks.slots.is_empty()
            && f.handles.is_empty()
            && !modes
                .iter()
                .any(|m| matches!(m, Mode::Exclusive | Mode::Digest { .. }))
        {
            return Ok(None);
        }
        if !f.rules.is_empty() || f.view {
            return Err("place obligations on the public caller of a borrowed helper".into());
        }
        let signature = parse::signature(&sig, false, names, sdk)?;
        Ok(Some(Self {
            signature,
            digest_result,
            modes,
            handles: f.handles.clone(),
            body: f.block.clone(),
        }))
    }
}

impl Scope<'_> {
    // Private Rust calls retain the live slice length and erase only the
    // caller's upper bound. A nested helper can accept any other length,
    // including zero, without interpreting the backing word as a public
    // SDK argument. Direct and inlined helper calls share this coercion.
    fn rust_argument(&mut self, arg: &E, ty: &Ty) -> Res<Expr> {
        if matches!(ty, Ty::Text(u32::MAX)) {
            if !self.static_message(arg) {
                return Err("a &'static str parameter needs a static message".into());
            }
            return Ok(self.borrowed_text(arg)?.array_view(ty.clone()));
        }
        let Ty::Slice(item, u32::MAX) = ty else {
            return self.expr(arg, Some(ty));
        };
        let view = self.native_slice(arg, item.as_ref().clone())?;
        Ok(if view.ty == *ty {
            view
        } else {
            view.array_view(ty.clone())
        })
    }

    pub(super) fn rust_arguments(
        &mut self,
        id: &str,
        args: &[&E],
        params: &[(String, Ty)],
    ) -> Res<Vec<Expr>> {
        count(id, args.len(), params.len())?;
        args.iter()
            .zip(params)
            .map(|(arg, (_, ty))| self.rust_argument(arg, ty))
            .collect()
    }

    pub(super) fn helper(&mut self, id: &str, args: Args) -> Res<Expr> {
        self.apply_helper(id, args, None)
    }

    pub(super) fn apply_helper(
        &mut self,
        id: &str,
        args: Args,
        receiver: Option<(Option<borrows::Place>, Expr)>,
    ) -> Res<Expr> {
        let helper = &self.defs.helpers[id];
        let sig = &helper.signature;
        let first = usize::from(receiver.is_some());
        count(id, args.len() + first, sig.args.len())?;
        let loans = self.loaned.clone();
        // Dot syntax reserves the receiver before evaluating arguments.
        // An argument may inspect that place but cannot overwrite it.
        let reserved = receiver
            .as_ref()
            .and_then(|(p, _)| p.as_ref().map(|p| p.slot));
        let mut inputs: Vec<_> = receiver.into_iter().collect();
        let mut handles = BTreeMap::new();
        for ((arg, (_, ty)), mode) in args
            .into_iter()
            .zip(&sig.args[first..])
            .zip(&helper.modes[first..])
        {
            if let Some(handle) = helper.handles.get(&inputs.len()) {
                inputs.push((None, self.capture_handle(handle, arg, &mut handles)?));
                continue;
            }
            let (place, value) = match mode {
                Mode::Exclusive => {
                    let (place, v) = self.mutable_place(arg)?;
                    if v.ty != *ty {
                        return Err(format!("expected mutable {ty:?}, got {:?}", v.ty));
                    }
                    self.loaned.insert(place.slot);
                    (Some(place), v)
                }
                _ => (None, self.rust_argument(arg, ty)?),
            };
            inputs.push((place, value));
        }
        self.inline_helper(id, helper, inputs, loans, reserved, handles)
    }

    pub(super) fn inline_helper(
        &mut self,
        id: &str,
        helper: &Helper,
        inputs: Vec<(Option<borrows::Place>, Expr)>,
        loans: BTreeSet<u32>,
        reserved: Option<u32>,
        captures: BTreeMap<String, sdk::Handle>,
    ) -> Res<Expr> {
        if self.spec {
            return Err("a borrowed helper cannot appear in a specification".into());
        }
        self.inline_calls += 1;
        if self.inline_calls > 256 {
            return Err("at most 256 borrowed helper expansions per function".into());
        }
        let sig = &helper.signature;
        let mut code = vec![];
        for (i, ((place, value), mode)) in inputs.iter().zip(&helper.modes).enumerate() {
            if i != 0
                && reserved.is_some_and(|slot| {
                    place.as_ref().is_some_and(|p| p.slot == slot)
                        || assignment::writes_local(&value.code, slot)
                })
            {
                return Err("cannot modify a reserved receiver in a method argument".into());
            }
            if matches!(mode, Mode::Digest { .. }) && !self.is_digest(value) {
                return Err(format!(
                    "{id} expects a digest from sha256, keccak256 or __check_auth"
                ));
            }
            if let Some(place) = place {
                if self.references.get(&place.slot).is_some_and(|d| *d > 0)
                    && !self.aliases.contains_key(&place.slot)
                {
                    return Err("cannot modify a shared receiver or argument".into());
                }
            }
        }
        if !self.expanding.insert(id.to_owned()) {
            return Err(format!("recursive borrowed helper {id}"));
        }
        let names = std::mem::take(&mut self.names);
        let handles = std::mem::replace(&mut self.handles, captures);
        let literals = std::mem::take(&mut self.literals);
        let iteration = self.iteration.take();
        let env = self.env;
        self.install_env(id);
        let associated =
            std::mem::replace(&mut self.associated, self.defs.associated.get(id).cloned());
        for (((name, _), mode), (place, value)) in sig.args.iter().zip(&helper.modes).zip(inputs) {
            if self.env == Some(name) {
                return Err(format!("reserved local {name}"));
            }
            if self.handles.contains_key(name) {
                // Only capture setup belongs here. No closure or service
                // object is materialized on the guest operand stack.
                code.extend(value.code);
                continue;
            }
            let key = syn::Ident::new(name, proc_macro2::Span::call_site());
            if let Some(place) = place {
                self.bind_borrow(&key, place, value, &mut code)?;
            } else {
                let mutable =
                    matches!(mode, Mode::Value(true) | Mode::Digest { mutable: true, .. });
                let slot = self.bind(name, value.ty, mutable)?;
                if matches!(mode, Mode::Digest { .. }) {
                    self.digests.insert(slot, !mutable);
                }
                if matches!(mode, Mode::Shared | Mode::Digest { shared: true, .. }) {
                    self.references.insert(slot, 1);
                }
                code.extend(value.code);
                code.push(Step::Set(slot));
            }
        }
        let body = E::Block(syn::ExprBlock {
            attrs: vec![],
            label: None,
            block: helper.body.clone(),
        });
        let mut result = self.callback_body(&body, Some(&sig.ret))?;
        if helper.digest_result {
            result = self.digest_result(id, result)?;
        }
        self.names = names;
        self.handles = handles;
        self.literals = literals;
        self.iteration = iteration;
        self.env = env;
        self.associated = associated;
        self.loaned = loans;
        self.expanding.remove(id);
        Ok(pattern::append(code, result))
    }
}
