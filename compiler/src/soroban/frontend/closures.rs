//! Inline one-shot Rust callbacks. Parameters are scoped locals, so a
//! callback can shadow a name without changing the caller's binding.
use super::*;
mod bound;
mod parameters;
mod transfer;
pub(super) use bound::Bound;
use transfer::references;

impl<'a> Scope<'a> {
    pub(super) fn pair_value(
        &mut self,
        a: Expr,
        b: Expr,
        depths: [usize; 2],
        code: &mut Code,
    ) -> Expr {
        let ty = Ty::Tuple(vec![a.ty.clone(), b.ty.clone()]);
        let pair = Expr::call(Op::Pack(vec![]), vec![a, b], ty);
        if depths == [0, 0] {
            return pair;
        }
        let slot = self.locals.len() as u32;
        self.tuple_refs.insert(slot, depths.to_vec());
        self.save(pair, code)
    }
    pub(super) fn tuple_depths(&self, v: &Expr) -> Option<&[usize]> {
        if let [Step::Get(i)] = v.code.as_slice() {
            self.tuple_refs.get(i).map(Vec::as_slice)
        } else {
            None
        }
    }
    pub(super) fn pair_depths(&self, v: &Expr) -> Option<[usize; 2]> {
        self.tuple_depths(v)?.try_into().ok()
    }

    // The SDK's contractargs macro returns one shared reference per
    // argument. Keep these depths on the source tuple only. Conversion
    // to Vec<Val> must still use the single packed host vector.
    pub(super) fn generated_arguments(&self, e: &E) -> bool {
        let E::Call(call) = borrows::strip(e) else {
            return false;
        };
        path(&call.func).is_ok_and(|id| {
            self.defs.builders.contains_key(&id) || calls::token_builder(&id).is_some()
        })
    }
    pub(super) fn reference_depth(&self, value: &E) -> usize {
        match value {
            E::Reference(r) if r.mutability.is_none() => 1 + self.reference_depth(&r.expr),
            E::Field(f) if self.borrowed_event_field(f, false) => 1,
            E::Field(f) => {
                if let syn::Member::Unnamed(i) = &f.member {
                    if self.borrowed_tree_pair(&f.base) || self.generated_arguments(&f.base) {
                        return 1;
                    }
                    path(&f.base)
                        .ok()
                        .and_then(|name| self.names.get(&name))
                        .and_then(|(slot, _)| self.tuple_refs.get(slot))
                        .and_then(|parts| parts.get(i.index as usize))
                        .copied()
                        .unwrap_or(0)
                } else {
                    0
                }
            }
            E::Path(p) => p
                .path
                .get_ident()
                .and_then(|name| self.names.get(&name.to_string()))
                .and_then(|(slot, _)| self.references.get(slot).copied())
                .unwrap_or(0),
            E::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => {
                self.reference_depth(&u.expr).saturating_sub(1)
            }
            E::Paren(p) => self.reference_depth(&p.expr),
            E::Call(_) | E::MethodCall(_) if self.sdk_word_view(value, false).is_some() => 1,
            E::MethodCall(_) | E::Try(_) if self.guarded_receiver(value).is_some() => 1,
            E::MethodCall(m)
                if (m.method == "start" || m.method == "end")
                    && self.range_endpoint(&m.receiver) =>
            {
                1
            }
            E::MethodCall(m) if self.box_view(m).is_some() => 1,
            E::MethodCall(m) if self.pin_getter(m) => 1,
            E::MethodCall(m) if m.method == "kind" && !self.defs.inherent.contains_key("kind") => 1,
            E::Call(c) if path(&c.func).as_deref() == Ok("ParseIntError::kind") => 1,
            E::MethodCall(m) if self.entry_reference(m) => 1,
            E::MethodCall(m) if self.entry_value_type(m).is_some() => 1,
            E::MethodCall(m)
                if (m.method == "unwrap" || m.method == "expect")
                    && matches!(borrows::strip(&m.receiver), E::Field(f) if self.borrowed_event_field(f, true)) =>
            {
                1
            }
            E::MethodCall(m)
                if matches!(
                    m.method.to_string().as_str(),
                    "unwrap" | "unwrap_err" | "expect" | "expect_err"
                ) && (self.shared_collection_item(&m.receiver)
                    || matches!(views::view(&m.receiver), Ok(Some((_, false))))
                    || matches!(borrows::strip(&m.receiver),E::MethodCall(c) if slices::pieces::shared_chunk(&c.method.to_string()) || slices::detach::shared(c) || c.method=="peek")) =>
            {
                1
            }
            _ => 0,
        }
    }

    // Shared references in a value-only callback never escape. Preserve
    // the source depth (including &&T in slice predicates) for matching.
    pub(super) fn bind_shared(
        &mut self,
        mut pat: &syn::Pat,
        value: Expr,
        mut depth: usize,
        code: &mut Code,
    ) -> Res<()> {
        while let syn::Pat::Reference(p) = pat {
            if depth == 0 || p.mutability.is_some() {
                return Err("expected a shared callback reference".into());
            }
            depth -= 1;
            pat = &p.pat;
        }
        if depth > 0 && matches!(pat, syn::Pat::Ident(_)) {
            self.references.insert(self.locals.len() as u32, depth);
        }
        self.bind_value(pat, value, code)
    }

    // Storage may have to infer a key's value from a function item before
    // it can construct the callback argument. Resolve it without calling it.
    pub(super) fn callback_function(
        &self,
        expr: &E,
    ) -> Res<(&'a str, std::borrow::Cow<'a, Signature>)> {
        let path = path(expr)?;
        let path = self
            .qualified_method::<()>(&path, &mut [])?
            .unwrap_or(&path);
        let id = match path.split_once("::") {
            Some((ns, method)) if self.owns(ns, method) => method,
            _ => path,
        };
        let (name, sig) = self
            .defs
            .functions
            .get_key_value(id)
            .filter(|_| {
                !self.defs.environments.contains_key(id)
                    && !matches!(id, "__constructor" | "__check_auth")
            })
            .ok_or_else(|| format!("expected an inline closure or local callback, got {id}"))?;
        Ok((name, sig.rust_call(name, self.defs)?))
    }

    fn named_callback(&mut self, expr: &E, values: Vec<Expr>, hint: Option<&Ty>) -> Res<Expr> {
        if let Some(v) = self.nonzero_callback(expr, &values, hint)? {
            return Ok(v);
        }
        if let Some(v) = self.wrapper_callback(expr, &values, hint)? {
            return Ok(v);
        }
        let target = self.trait_target(expr, || values.first().map(|v| v.ty.clone()))?;
        let expr = target.as_ref().unwrap_or(expr);
        if !self.defs.templates.is_empty() {
            let args = values
                .iter()
                .map(specialize::Input::Value)
                .collect::<Vec<_>>();
            if let Some(v) = self.specialized(expr, &args, hint)? {
                return match hint {
                    Some(t) => v.expect(t),
                    None => Ok(v),
                };
            }
        }
        let (id, sig) = self.callback_function(expr)?;
        count(id, values.len(), sig.args.len())?;
        let mut code = Vec::new();
        for (i, (v, (_, t))) in values.into_iter().zip(&sig.args).enumerate() {
            // A checked SDK lookup can supply the exported wire type,
            // while a direct Rust function item takes its local carrier.
            // Convert that exact argument once, on the selected arm only.
            let arg = if v.ty != *t && v.ty == self.defs.functions[id].args[i].1 {
                self.coerce_presence(v, t)?
            } else {
                v.expect(t)?
            };
            code.extend(arg.code);
        }
        let ty = sig.ret.clone();
        code.push(self.instances.rust_invoke(id, sig));
        let result = Expr { ty, code };
        match hint {
            Some(ty) => result.expect(ty),
            None => Ok(result),
        }
    }

    pub(super) fn callback(
        &mut self,
        expr: &E,
        values: Vec<Expr>,
        borrowed: bool,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        self.callback_with_setup(expr, values, &[usize::from(borrowed)], hint, None)
    }

    // Repeated iterator callbacks capture their environment at construction,
    // before the first item, and retain private move state between calls.
    pub(super) fn callback_with_setup(
        &mut self,
        expr: &E,
        values: Vec<Expr>,
        references: &[usize],
        hint: Option<&Ty>,
        setup: Option<&mut Code>,
    ) -> Res<Expr> {
        self.inline(expr, values, references, hint, setup, None)
    }

    pub(super) fn mutable_callback(
        &mut self,
        expr: &E,
        input: Expr,
        place: borrows::Place,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        self.inline(expr, vec![input], &[1], hint, None, Some(place))
    }

    pub(super) fn inline(
        &mut self,
        expr: &E,
        values: Vec<Expr>,
        references: &[usize],
        hint: Option<&Ty>,
        setup: Option<&mut Code>,
        place: Option<borrows::Place>,
    ) -> Res<Expr> {
        let place = place.map(|p| (values.len() - 1, p));
        self.inline_at(expr, values, references, hint, setup, place)
    }

    pub(super) fn inline_at(
        &mut self,
        expr: &E,
        values: Vec<Expr>,
        references: &[usize],
        hint: Option<&Ty>,
        setup: Option<&mut Code>,
        place: Option<(usize, borrows::Place)>,
    ) -> Res<Expr> {
        self.inline_places(expr, values, references, hint, setup, place.as_slice())
    }

    // The caller provides distinct exclusive locations. Vec::dedup_by
    // uses two private element slots, one per comparator argument.
    pub(super) fn inline_places(
        &mut self,
        expr: &E,
        values: Vec<Expr>,
        references: &[usize],
        hint: Option<&Ty>,
        setup: Option<&mut Code>,
        places: &[(usize, borrows::Place)],
    ) -> Res<Expr> {
        if let Some(f) = self.captured(expr) {
            if let Some(rule) = &f.rule {
                if setup.is_some() {
                    rule.repeated()?;
                }
            }
            let mut init = vec![];
            let f = self.transfer_callback(f, expr, setup.unwrap_or(&mut init))?;
            let output = self.invoke_bound(f, values, references, hint, places)?;
            return Ok(pattern::append(init, output));
        }
        let E::Closure(f) = expr else {
            if !places.is_empty() {
                return Err("use a closure for this mutable callback".into());
            }
            if let Some(v) = self.outcome_callback(expr, &values, references, hint)? {
                return Ok(v);
            }
            if let Some(v) = self.parse_callback(expr, &values, references, hint)? {
                return Ok(v);
            }
            if let Some(v) = self.primitive_conversion_callback(expr, &values, references, hint)? {
                return Ok(v);
            }
            return self.named_callback(expr, values, hint);
        };
        self.inline_closure(f, values, references, hint, setup, places)
    }

    fn inline_closure(
        &mut self,
        f: &syn::ExprClosure,
        values: Vec<Expr>,
        references: &[usize],
        hint: Option<&Ty>,
        setup: Option<&mut Code>,
        places: &[(usize, borrows::Place)],
    ) -> Res<Expr> {
        if f.asyncness.is_some()
            || f.constness.is_some()
            || f.movability.is_some()
            || f.lifetimes.is_some()
        {
            return Err("use an ordinary synchronous closure".into());
        }
        count("callback", f.inputs.len(), values.len())?;
        let mut code = vec![];
        let names = self.names.clone();
        let loaned = self.loaned.clone();
        for (_, p) in places {
            self.loaned.insert(p.slot);
        }
        let handles = f.capture.is_some().then(|| self.handles.clone());
        if let Some(handles) = &handles {
            let init = setup.unwrap_or(&mut code);
            // A move closure mutates its own copy of captured locals.
            for (id, &(slot, mutable)) in &names {
                if mutable && !self.loaned.contains(&slot) && transfer::references(f, id) {
                    if self.aliases.contains_key(&slot) {
                        return Err("a move closure cannot capture a mutable reference".into());
                    }
                    let temp = self.duplicate_capture(slot, init);
                    self.name_slot(id, temp, true)?;
                }
            }
            for (name, handle) in handles {
                if let sdk::Handle::Callback(captured) = handle {
                    if transfer::references(f, name) {
                        let copy =
                            self.copy_closure(std::rc::Rc::clone(captured), init, &mut 256)?;
                        self.handles
                            .insert(name.clone(), sdk::Handle::Callback(copy));
                    }
                }
            }
        }
        let mut seen = BTreeSet::new();
        for (i, (arg, value)) in f.inputs.iter().zip(values).enumerate() {
            let place = places
                .iter()
                .find_map(|(param, p)| (*param == i).then_some(p));
            let depth = references.get(i).copied().unwrap_or(0);
            let mut pat = arg;
            if let syn::Pat::Type(p) = pat {
                let mut ty = &*p.ty;
                let mut levels = 0;
                while let syn::Type::Reference(t) = ty {
                    if t.mutability.is_some() != place.is_some() {
                        return Err("closure parameter does not match the callback input".into());
                    }
                    levels += 1;
                    ty = &t.elem;
                }
                if levels != depth || self.local_type(ty)? != value.ty {
                    return Err("closure parameter does not match the callback input".into());
                }
                pat = &p.pat;
            }
            let mut name = pat;
            while let syn::Pat::Reference(r) = name {
                name = &r.pat;
            }
            if let syn::Pat::Ident(p) = name {
                if !seen.insert(p.ident.to_string()) || p.by_ref.is_some() || p.subpat.is_some() {
                    return Err("use distinct callback parameter names".into());
                }
            }
            if let Some(p) = place {
                if let syn::Pat::Ident(id) = pat {
                    self.bind_borrow(&id.ident, p.clone(), value, &mut code)?;
                    continue;
                }
            }
            self.bind_shared(pat, value, depth, &mut code)?;
        }
        let result = match &f.output {
            syn::ReturnType::Default => self.callback_body(&f.body, hint)?,
            syn::ReturnType::Type(_, ty) => {
                let ty = self.local_type(ty)?;
                ty.valid(self.defs)?;
                let v = self.callback_body(&f.body, Some(&ty))?;
                match hint {
                    Some(expected) => v.expect(expected)?,
                    None => v,
                }
            }
        };
        self.names = names;
        if let Some(handles) = handles {
            self.handles = handles;
        }
        self.loaned = loaned;
        code.extend(result.code);
        Ok(Expr {
            ty: result.ty,
            code,
        })
    }
}
