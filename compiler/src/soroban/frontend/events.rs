//! Evaluate event field expressions once, in source order. The SDK encodes
//! topics and payload in declaration order, independent of struct shorthand.
use super::*;
use calls::host_expr;
use quote::ToTokens;
use sdk::Handle;
use stellar_xdr::ScSpecEventDataFormat as Format;
mod extensions;

// A derived event stays a lexical input. Only its captured fields have guest
// locals. Retain evidence for promoted borrows when a helper or a type
// annotation requires a longer lifetime than the declaration.
#[derive(Clone)]
pub(super) struct Capture {
    pub(super) owner: String,
    pub(super) fields: Vec<Expr>,
    pub(super) shared: bool,
    pub(super) permanent: BTreeSet<String>,
}

impl Capture {
    pub(super) fn unit(owner: String) -> Self {
        Self {
            owner,
            fields: vec![],
            shared: false,
            permanent: BTreeSet::new(),
        }
    }

    pub(super) fn require(&self, fields: &BTreeSet<String>) -> Res<()> {
        if let Some(field) = fields.difference(&self.permanent).next() {
            return Err(format!(
                "event field {}.{field} needs a 'static reference to a scalar literal or constant",
                self.owner
            ));
        }
        Ok(())
    }
}

pub(super) fn event_type(
    defs: &Defs,
    segment: &syn::PathSegment,
    declared: Option<&syn::Generics>,
) -> Res<(String, BTreeSet<String>)> {
    let name = segment.ident.to_string();
    let event = defs
        .events
        .get(&name)
        .ok_or_else(|| format!("unknown event {name}"))?;
    let mut permanent = event.borrows.permanent.clone();
    if !segment.arguments.is_none() {
        let arity = event.borrows.parameters.len();
        let wrong = || format!("expected {arity} lifetime arguments for {name}");
        let args = match &segment.arguments {
            syn::PathArguments::AngleBracketed(args) if args.args.len() == arity => args,
            _ => return Err(wrong()),
        };
        for (arg, fields) in args.args.iter().zip(&event.borrows.parameters) {
            let syn::GenericArgument::Lifetime(lifetime) = arg else {
                return Err(wrong());
            };
            if lifetime.ident == "static" {
                permanent.extend(fields.iter().cloned());
            } else if lifetime.ident != "_"
                && declared.is_some_and(|params| {
                    !params
                        .lifetimes()
                        .any(|p| p.lifetime.ident == lifetime.ident)
                })
            {
                return Err(format!(
                    "undeclared lifetime {lifetime} on event parameter {name}"
                ));
            }
        }
    }
    Ok((name, permanent))
}

pub(super) fn operand(expr: &E) -> (&E, bool) {
    let mut value = borrows::strip(expr);
    let mut borrowed = false;
    while let E::Reference(r) = value {
        if r.mutability.is_some() {
            break;
        }
        borrowed = true;
        value = borrows::strip(&r.expr);
    }
    (value, borrowed)
}

fn literal_owner(s: &syn::ExprStruct) -> Option<&syn::PathSegment> {
    (s.qself.is_none() && s.path.segments.len() == 1).then(|| &s.path.segments[0])
}

fn symbol(s: &str) -> Expr {
    Expr::call(Op::Data(s.as_bytes().to_vec()), vec![], Ty::Symbol)
}

fn tuple_borrows<'a>(borrows: &'a EventBorrows, field: &str) -> impl Iterator<Item = &'a String> {
    let prefix = format!("{field}.");
    borrows
        .fields
        .iter()
        .chain(&borrows.optional)
        .filter(move |p| p.starts_with(&prefix))
}

fn vector(values: Vec<Expr>) -> Res<Expr> {
    let items = values
        .into_iter()
        .map(|v| v.expect(&Ty::Val))
        .collect::<Res<_>>()?;
    Ok(Expr::call(
        Op::Pack(vec![]),
        items,
        Ty::Vec(Box::new(Ty::Val)),
    ))
}

impl Scope<'_> {
    // A contractevent is a Rust struct on the guest. A typed binding
    // constrains its owner and borrow without adding a UDT to the ABI.
    pub(super) fn bind_typed_event(
        &mut self,
        p: &syn::PatType,
        init: &syn::LocalInit,
        code: &mut Code,
    ) -> Res<bool> {
        let (ty, shared) = match p.ty.as_ref() {
            syn::Type::Reference(r) if r.mutability.is_none() => (&*r.elem, true),
            ty => (ty, false),
        };
        let syn::Type::Path(t) = ty else {
            return Ok(false);
        };
        if t.qself.is_some() || t.path.segments.len() != 1 {
            return Ok(false);
        }
        let segment = &t.path.segments[0];
        if !self.defs.events.contains_key(&segment.ident.to_string()) {
            return Ok(false);
        }
        let (owner, permanent) = event_type(self.defs, segment, None)?;
        if let syn::Pat::Ident(id) = p.pat.as_ref() {
            if init.diverge.is_none() && self.bind_handle(&p.pat, &init.expr, None, code)? {
                if let Some(Handle::Event(capture)) = self.handles.get(&id.ident.to_string()) {
                    if capture.owner == owner && capture.shared == shared {
                        capture.require(&permanent)?;
                        return Ok(true);
                    }
                }
            }
        }
        Err(format!(
            "expected a matching {}{owner} event binding",
            if shared { "&" } else { "" }
        ))
    }

    fn bound_event(&self, base: &E) -> Option<(&str, &[Expr])> {
        let (base, _) = operand(base);
        let (base, deref) = match base {
            E::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => (borrows::strip(&u.expr), true),
            other => (other, false),
        };
        let E::Path(path) = base else { return None };
        let name = path.path.get_ident()?;
        match self.handles.get(&name.to_string())? {
            Handle::Event(capture) if !deref || capture.shared => {
                Some((&capture.owner, &capture.fields))
            }
            _ => None,
        }
    }

    pub(super) fn borrowed_event_field(&self, field: &syn::ExprField, payload: bool) -> bool {
        // Follow numbered projections back to the event. An Option around
        // a tuple is absent from the borrow path after unwrap or expect.
        let mut positions = Vec::new();
        let mut field = field;
        let mut path = loop {
            match &field.member {
                syn::Member::Named(member) => break member.to_string(),
                syn::Member::Unnamed(index) => positions.push(index.index),
            }
            let base = borrows::strip(&field.base);
            let base = match base {
                E::MethodCall(m) if m.method == "unwrap" || m.method == "expect" => {
                    borrows::strip(&m.receiver)
                }
                other => other,
            };
            let E::Field(inner) = base else {
                return false;
            };
            field = inner;
        };
        for index in positions.into_iter().rev() {
            path.push('.');
            path.push_str(&index.to_string());
        }
        let event = match operand(&field.base).0 {
            E::Struct(s) => {
                literal_owner(s).and_then(|part| self.defs.events.get(&part.ident.to_string()))
            }
            base => self
                .bound_event(base)
                .and_then(|(owner, _)| self.defs.events.get(owner)),
        };
        event.is_some_and(|event| {
            let fields = if payload {
                &event.borrows.optional
            } else {
                &event.borrows.fields
            };
            fields.contains(&path)
        })
    }

    // Erasing a required 'static borrow is safe only for a promoted
    // value. Check both the source and its lowered constant: an argument,
    // a local variable or a call that happens to return 1 is insufficient.
    fn promoted_event_borrow(&self, expr: &E, value: &Expr) -> bool {
        let E::Reference(r) = borrows::strip(expr) else {
            return false;
        };
        if !(value.ty.primitive() || value.ty == Ty::Bool)
            || !matches!(
                value.code.as_slice(),
                [Step::Call(Call {
                    op: Op::Literal(_),
                    ..
                })]
            )
        {
            return false;
        }
        match borrows::strip(&r.expr) {
            E::Lit(_) => true,
            E::Unary(u) => {
                matches!(u.op, syn::UnOp::Neg(_)) && matches!(borrows::strip(&u.expr), E::Lit(_))
            }
            source @ E::Path(_) => path(source).is_ok_and(|id| {
                self.defs.constants.contains_key(&id) && !self.names.contains_key(&id)
            }),
            _ => false,
        }
    }

    pub(super) fn event_field(&mut self, field: &syn::ExprField) -> Res<Option<Expr>> {
        let base = operand(&field.base).0;
        let mut code = vec![];
        let literal;
        let (name, values) = match base {
            E::Struct(s) if self.inline_event(base) => {
                // Even a single projection must run every initializer
                // once, in source order, before selecting the field.
                literal = self.event_fields(s, false, &mut code)?;
                (literal.owner.as_str(), literal.fields.as_slice())
            }
            _ => match self.bound_event(base) {
                Some(event) => event,
                None => return Ok(None),
            },
        };
        let key = field.member.to_token_stream().to_string();
        let index = self.defs.events[name]
            .fields
            .iter()
            .position(|(id, _)| *id == key)
            .ok_or_else(|| format!("unknown {name} field {key}"))?;
        Ok(Some(pattern::append(code, values[index].clone())))
    }

    // The older SDK entry point takes Topics and IntoVal rather than a
    // derived event. Preserve the argument evaluations even for empty
    // topics and keep this emission visible to the normal effect checks.
    pub(super) fn publish_topics(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        let args = m.args.iter().collect::<Args>();
        count("publish", args.len(), 2)?;
        let [t, d] = sdk::arguments::types(m)?;
        // Rust evaluates both actual arguments before entering publish.
        // A private IntoVal may observe state written by the data argument.
        let mut code = vec![];
        let (topics, data) = match args[0] {
            E::Tuple(tuple) if tuple.elems.len() <= 13 => {
                let fields = self.service_fields(tuple, t)?;
                let data = self.service_argument(args[1], d)?;
                let capture = !matches!(data.code.as_slice(), [Step::Get(_)]);
                let words = self.service_words(fields, capture, &mut code)?;
                let data = if capture {
                    self.save(data, &mut code)
                } else {
                    data
                };
                (vector(words)?, data)
            }
            other => {
                let v = self.service_argument(other, t)?;
                let data = self.service_argument(args[1], d)?;
                let (v, data) = if matches!(data.code.as_slice(), [Step::Get(_)]) {
                    (v, data)
                } else {
                    (self.save(v, &mut code), self.save(data, &mut code))
                };
                let topics = match v.ty {
                    Ty::Void => {
                        let mut setup = v.code;
                        setup.push(Step::Drop);
                        pattern::append(setup, vector(vec![])?)
                    }
                    // Tuple locals already use a host vector. Expose its
                    // fields to the same proof model as a literal topic list.
                    Ty::Tuple(_) => {
                        let v = self.tuple_wire(v)?;
                        v.ty.wire_safe()?;
                        Expr::call(Op::Representation, vec![v], Ty::Vec(Box::new(Ty::Val)))
                    }
                    // SDK Topics accepts Vec<T> by reusing the VecObject.
                    // No item decoder or encoder is run at publication.
                    Ty::Vec(_) => match self.defs.guest_collection(&v.ty) {
                        Some(wire) => v.array_view(wire),
                        None => v,
                    },
                    _ if self.defs.uses_argument_marker(&v.ty, "Topics") => {
                        self.marked_arguments(v)?
                    }
                    _ => return Err("publish expects a topic tuple or an SDK Vec".into()),
                };
                (topics, data)
            }
        };
        topics.ty.wire_safe()?;
        let data = self.convert_sdk(data, Ty::Val, false)?;
        Ok(pattern::append(
            code,
            Expr::call(Op::Publish, vec![topics, data], Ty::Void),
        ))
    }

    fn event_reference(
        &mut self,
        arg: &E,
        expected: &Ty,
        field: &str,
        permanent: &mut BTreeSet<String>,
    ) -> Res<Expr> {
        if self.reference_depth(arg) == 0 {
            return Err(format!("borrow the value of event field {field}"));
        }
        // A borrow does not perform a value conversion such as U32 -> Val
        // or BytesN -> Bytes. Local record tags can still need the exact
        // corresponding wire representation.
        let raw = self.expression(operand(arg).0, Some(expected))?;
        self.inference.constrain(&raw, expected);
        if raw.ty != *expected
            && self.wire_shape(&raw.ty).as_ref() != Some(expected)
            && self.wire_shape(expected).as_ref() != Some(&raw.ty)
        {
            return Err(format!(
                "expected &{expected:?} for event field {field}, got &{:?}",
                raw.ty
            ));
        }
        let value = self.coerce_presence(raw, expected)?;
        if self.promoted_event_borrow(arg, &value) {
            permanent.insert(field.to_string());
        }
        Ok(value)
    }

    // Preserve the original tuple shape. Only a reference itself is
    // erased. A missing option satisfies all its component lifetimes
    // without evaluating any payload, and both arms of an if must meet
    // a 'static requirement independently.
    fn event_member(
        &mut self,
        source: &E,
        ty: &Ty,
        field: &str,
        borrows: &EventBorrows,
        permanent: &mut BTreeSet<String>,
    ) -> Res<Expr> {
        if borrows.fields.contains(field) {
            return self.event_reference(source, ty, field, permanent);
        }
        let optional = borrows.optional.contains(field);
        if !optional && tuple_borrows(borrows, field).next().is_none() {
            if field.contains('.') && self.reference_depth(source) != 0 {
                return Err(format!("expected an owned value for event field {field}"));
            }
            return self.expr(source, Some(ty));
        }
        let source = borrows::strip(source);
        match source {
            E::Block(b) if b.label.is_none() => {
                if let [syn::Stmt::Expr(value, None)] = b.block.stmts.as_slice() {
                    return self.event_member(value, ty, field, borrows, permanent);
                }
            }
            E::If(i) => {
                if let ([syn::Stmt::Expr(yes, None)], Some((_, no))) =
                    (i.then_branch.stmts.as_slice(), &i.else_branch)
                {
                    let names = self.names.clone();
                    let loans = self.loaned.clone();
                    let (test, setup) = self.condition(&i.cond)?;
                    let mut left = permanent.clone();
                    let yes = self.event_member(yes, ty, field, borrows, &mut left)?;
                    self.names = names;
                    self.loaned = loans;
                    let no = self.event_member(no, ty, field, borrows, permanent)?;
                    permanent.retain(|key| left.contains(key));
                    return expr::branch(test, pattern::append(setup, yes), no);
                }
            }
            _ => {}
        }
        if let Ty::Tuple(parts) = ty {
            let E::Tuple(t) = source else {
                return Err(format!(
                    "expected a tuple with borrowed values for event field {field}"
                ));
            };
            count(field, t.elems.len(), parts.len())?;
            let mut values = Vec::with_capacity(parts.len());
            for (i, (item, target)) in t.elems.iter().zip(parts).enumerate() {
                values.push(self.event_member(
                    item,
                    target,
                    &format!("{field}.{i}"),
                    borrows,
                    permanent,
                )?);
            }
            return Ok(Expr::call(Op::Pack(vec![]), values, ty.clone()));
        }
        match (source, ty) {
            (_, Ty::Option(_) | Ty::LocalOption(_)) if self.bare_none(source) => {
                if optional {
                    permanent.insert(field.to_string());
                }
                permanent.extend(tuple_borrows(borrows, field).cloned());
                Ok(outcomes::absent(None, ty))
            }
            (E::Call(c), Ty::Option(inner) | Ty::LocalOption(inner))
                if path(&c.func).is_ok_and(|id| outcomes::variant(&id) == Some("Some")) =>
            {
                count("Some", c.args.len(), 1)?;
                let payload = if optional {
                    self.event_reference(&c.args[0], inner, field, permanent)?
                } else {
                    self.event_member(&c.args[0], inner, field, borrows, permanent)?
                };
                Ok(outcomes::wrap(payload, ty))
            }
            (E::MethodCall(m), _)
                if optional
                    && m.method == "as_ref"
                    && m.args.is_empty()
                    && m.turbofish.is_none() =>
            {
                // Option<T>::as_ref borrows only the active payload.
                self.expr(&m.receiver, Some(ty))
            }
            _ => Err(format!(
                "borrow the value of event field {field} with Some, option.as_ref() or None"
            )),
        }
    }

    fn event_fields(&mut self, s: &syn::ExprStruct, direct: bool, code: &mut Code) -> Res<Capture> {
        let segment = literal_owner(s).ok_or("expected a concrete event owner")?;
        let (name, required) = event_type(self.defs, segment, None)?;
        let event = &self.defs.events[&name];
        if s.rest.is_some() || s.fields.len() != event.fields.len() {
            return Err(format!("provide every field of {name} exactly once"));
        }
        let mut args = BTreeMap::new();
        let mut permanent = BTreeSet::new();
        let ordered = s
            .fields
            .iter()
            .zip(&event.fields)
            .all(|(f, (id, _))| f.member.to_token_stream().to_string() == *id);
        for f in &s.fields {
            let key = f.member.to_token_stream().to_string();
            let (_, ty) = event
                .fields
                .iter()
                .find(|(id, _)| *id == key)
                .ok_or_else(|| format!("unknown {name} field {key}"))?;
            // A captured event still has Rust fields. Preserve local tags
            // where serialization recovers the exact declared SDK type.
            // A literal published directly has no subsequent field reads.
            let local = ty.clone().local(self.defs);
            let keep = self.sparse_local(ty).is_some()
                || (!direct
                    && !self.defs.contracts.is_empty()
                    && (self.wire_shape(&local).as_ref() == Some(ty)
                        || tuple_borrows(&event.borrows, &key).next().is_some()));
            let target = if keep { &local } else { ty };
            let v = self.event_member(&f.expr, target, &key, &event.borrows, &mut permanent)?;
            // Evaluate in source order, then encode in declaration order.
            let v = if ordered && direct {
                v
            } else {
                // Keep a projected tuple's references available to a
                // subsequent tuple binding or destructuring pattern.
                if let Ty::Tuple(parts) = target {
                    let depths = (0..parts.len())
                        .map(|i| usize::from(event.borrows.fields.contains(&format!("{key}.{i}"))))
                        .collect::<Vec<_>>();
                    if depths.contains(&1) {
                        self.tuple_refs.insert(self.locals.len() as u32, depths);
                    }
                }
                self.save(v, code)
            };
            if args.insert(key.clone(), v).is_some() {
                return Err(format!("duplicate {name} field {key}"));
            }
        }
        let values = event
            .fields
            .iter()
            .map(|(id, _)| args.remove(id).unwrap())
            .collect();
        let capture = Capture {
            owner: name,
            fields: values,
            shared: false,
            permanent,
        };
        capture.require(&required)?;
        Ok(capture)
    }

    pub(super) fn inline_event(&self, expr: &E) -> bool {
        match operand(expr).0 {
            E::Struct(s) => literal_owner(s)
                .is_some_and(|part| self.defs.events.contains_key(&part.ident.to_string())),
            E::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => {
                matches!(self.handle(&u.expr), Some(Handle::Event(_)))
            }
            _ => false,
        }
    }

    pub(super) fn capture_event(
        &mut self,
        expr: &E,
        direct: bool,
        autoborrow: bool,
        code: &mut Code,
    ) -> Res<Capture> {
        let (value, borrowed) = operand(expr);
        let mut capture = match value {
            E::Struct(s) => self.event_fields(s, direct, code)?,
            E::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => {
                let Some(Handle::Event(mut event)) = self.handle(&u.expr) else {
                    return Err("expected a shared event reference".into());
                };
                if !event.shared && !operand(&u.expr).1 {
                    return Err("expected a shared event reference".into());
                }
                if !borrowed && !autoborrow {
                    return Err("cannot move an event out of a shared reference".into());
                }
                event.shared = true;
                event
            }
            _ => match self.handle(value) {
                Some(Handle::Event(event)) => event,
                _ => return Err("expected an event struct literal or a bound event".into()),
            },
        };
        capture.shared |= borrowed;
        Ok(capture)
    }

    // The SDK trait, the concrete event and <T as Event> all invoke the
    // same methods. Resolve the owner syntactically before evaluating any
    // operand. The Rattle EventName::publish(field, ...) shorthand still
    // belongs to the positional event path in calls.rs.
    pub(super) fn event_call(&mut self, call: &syn::ExprCall) -> Res<Option<Expr>> {
        let E::Path(p) = &*call.func else {
            return Ok(None);
        };
        let parts = &p.path.segments;
        let method = parts.last().unwrap();
        let id = method.ident.to_string();
        if !matches!(id.as_str(), "publish" | "topics" | "data") {
            return Ok(None);
        }
        let via_trait = parts.len() == 2 && parts[0].ident == "Event";
        if let Some(out) = self.extension_event_call(call, p, &id, via_trait)? {
            return Ok(Some(out));
        }
        let owner = if let Some(q) = &p.qself {
            if !((via_trait && q.as_token.is_some()) || (parts.len() == 1 && q.as_token.is_none()))
            {
                return Ok(None);
            }
            let syn::Type::Path(t) = &*q.ty else {
                return Err("expected a concrete event owner".into());
            };
            if t.qself.is_some() || t.path.segments.len() != 1 {
                return Err("expected a concrete event owner".into());
            }
            Some(&t.path.segments[0])
        } else if parts.len() == 2 && self.defs.events.contains_key(&parts[0].ident.to_string()) {
            if id == "publish"
                && !call.args.get(1).is_some_and(|e| self.is_env(e))
                && !call.args.first().is_some_and(|e| {
                    let (v, _) = operand(e);
                    self.inline_event(v) || matches!(self.handle(v), Some(Handle::Event(..)))
                })
            {
                return Ok(None);
            }
            Some(&parts[0])
        } else if via_trait {
            None
        } else {
            return Ok(None);
        };
        if !method.arguments.is_none() || (via_trait && !parts[0].arguments.is_none()) {
            return Err("event methods take no generic arguments".into());
        }
        let owner = owner
            .map(|segment| event_type(self.defs, segment, None))
            .transpose()?;
        count(&id, call.args.len(), 2)?;
        self.require_env(Some(&call.args[1]))?;
        self.lower_event(&call.args[0], &id, owner, true).map(Some)
    }

    pub(super) fn publish_event(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        let [ty] = sdk::arguments::types(m)?;
        if let Some(out) = self.publish_extension(&m.args[0], ty)? {
            return Ok(out);
        }
        let owner = match ty {
            Some(syn::Type::Path(t)) if t.qself.is_none() && t.path.segments.len() == 1 => {
                Some(event_type(self.defs, &t.path.segments[0], None)?)
            }
            Some(_) => return Err("expected a concrete event type".into()),
            None => None,
        };
        self.lower_event(&m.args[0], "publish", owner, true)
    }

    pub(super) fn event_method(&mut self, receiver: &E, id: &str) -> Res<Expr> {
        self.lower_event(receiver, id, None, false)
    }

    // Option around a tuple and Option inside it have separate presence
    // bits. Only serialize a present tuple, and keep a local Some(&Void)
    // intact for later reads of the event. Both types here come from the
    // same declared field, never from a caller-supplied coercion.
    fn event_wire(&mut self, value: Expr, target: &Ty) -> Res<Expr> {
        if value.ty == *target {
            return Ok(value);
        }
        let mut code = Vec::new();
        let wire = match (&value.ty, target) {
            (Ty::Option(from), Ty::Option(to)) => {
                let from = from.clone();
                let item = self.save(value, &mut code);
                let payload = self.event_wire(outcomes::get(&item, &from), to)?;
                expr::select(
                    outcomes::present(&item),
                    outcomes::wrap(payload, target),
                    outcomes::absent(None, target),
                )
            }
            (Ty::Tuple(_), Ty::Tuple(parts)) => {
                let tuple = self.save(value, &mut code);
                let mut values = Vec::with_capacity(parts.len());
                for (i, part) in parts.iter().enumerate() {
                    let item = self.project(tuple.clone(), i.to_string())?;
                    values.push(self.event_wire(item, part)?);
                }
                Expr::call(Op::Pack(vec![]), values, target.clone())
            }
            _ => return self.coerce_presence(value, target),
        };
        Ok(pattern::append(code, wire))
    }

    fn lower_event(
        &mut self,
        receiver: &E,
        id: &str,
        owner: Option<(String, BTreeSet<String>)>,
        explicit: bool,
    ) -> Res<Expr> {
        let mut code = vec![];
        let capture = self.capture_event(receiver, id == "publish", !explicit, &mut code)?;
        if let Some((expected, permanent)) = owner {
            if expected != capture.owner {
                return Err(format!("expected event {expected}, got {}", capture.owner));
            }
            capture.require(&permanent)?;
        }
        let Capture {
            owner: name,
            fields: values,
            shared,
            ..
        } = capture;
        if explicit && !shared {
            return Err(format!("borrow the {name} receiver for Event::{id}"));
        }
        let event = &self.defs.events[&name];
        // Encode only the fields used by this operation. Keep the capture
        // intact, and reuse each wire value for the sparse map's omission
        // check and insertion.
        let mut encoded = Vec::with_capacity(values.len());
        for (i, value) in values.into_iter().enumerate() {
            let ty = &event.fields[i].1;
            let needed = id == "publish" || (id == "topics") == event.topics.contains(&i);
            if needed && value.ty != *ty {
                let wire = if self.sparse_local(ty).is_some() {
                    // Nested Option/Result fields have the same single
                    // word encoder as SDK collection members.
                    self.collection_word(value, ty)?
                } else {
                    self.event_wire(value, ty)?
                };
                // A direct publish can still contain initializer code.
                // Preserve its place in the original evaluation order.
                encoded.push(if id == "publish" {
                    wire
                } else {
                    self.save(wire, &mut code)
                });
            } else {
                encoded.push(value);
            }
        }
        let values = encoded;
        let output = if id == "publish" {
            Expr::call(Op::Event(name), values, Ty::Void)
        } else if id == "topics" {
            let mut topics = event.prefixes.iter().map(|s| symbol(s)).collect::<Vec<_>>();
            topics.extend(event.topics.iter().map(|&i| values[i].clone()));
            vector(topics)?
        } else {
            let fields = values
                .into_iter()
                .enumerate()
                .filter(|(i, _)| !event.topics.contains(i))
                .map(|(i, v)| (&event.fields[i].0, v));
            match event.format {
                Format::SingleValue => fields
                    .map(|(_, v)| v)
                    .next()
                    .unwrap_or_else(Expr::void)
                    .expect(&Ty::Val)?,
                Format::Vec => vector(fields.map(|(_, v)| v).collect())?.expect(&Ty::Val)?,
                Format::Map => {
                    let ty = Ty::Map(Box::new(Ty::Symbol), Box::new(Ty::Val));
                    let mut map = host_expr("map_new", vec![], ty.clone());
                    for (key, value) in fields {
                        let sparse = event.sparse
                            && matches!(
                                value.ty,
                                Ty::Void | Ty::Val | Ty::Option(_) | Ty::Result(..)
                            );
                        let value = value.expect(&Ty::Val)?;
                        if sparse {
                            map = self.save(map, &mut code);
                            let skip = Expr::call(Op::IsVal(None), vec![value.clone()], Ty::Bool);
                            let put = host_expr(
                                "map_put",
                                vec![map.clone(), symbol(key), value],
                                ty.clone(),
                            );
                            map = expr::select(skip, map, put);
                        } else {
                            map = host_expr("map_put", vec![map, symbol(key), value], ty.clone());
                        }
                    }
                    map.expect(&Ty::Val)?
                }
            }
        };
        code.extend(output.code);
        Ok(Expr {
            ty: output.ty,
            code,
        })
    }
}
