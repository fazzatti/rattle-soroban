//! Type-check expressions, resolve effects and assign Wasm local indices.
mod address_payload;
mod arrays;
pub(super) use arrays::pack as array_pack;
mod assignment;
mod borrows;
mod boxed;
mod bytes;
mod calls;
mod closures;
mod collections;
mod combinators;
mod conditions;
pub(super) mod constants;
mod control;
mod conversions;
mod crypto;
mod curves;
mod deploy;
mod diagnostics;
mod enums;
mod events;
mod expr;
mod fallible;
mod format;
mod guarded;
mod heap;
pub(super) use heap::empty as empty_heap;
mod helpers;
pub(super) use helpers::Helper;
mod inference;
mod iteration;
mod iterators;
mod laws;
mod local_traits;
mod mutation;
mod nonzero;
mod numbers;
mod order;
mod outcomes;
mod owned_text;
mod pattern;
mod position;
mod primitive_conversion;
mod prng;
mod ranges;
mod receivers;
mod records;
mod rules;
mod scalars;
mod scratch;
mod text;
mod trait_calls;
mod trees;
pub(super) use rules::rule_shape;
mod chars;
mod sdk;
mod slices;
mod solidity;
mod specialize;
mod storage;
mod val;
mod views;
mod word_ops;
mod xdr;
use super::*;
use syn::spanned::Spanned;
type E = syn::Expr;
type Args<'a> = Vec<&'a E>;

struct Scope<'a> {
    defs: &'a Defs,
    schema: &'a mut storage::Schema,
    instances: &'a mut specialize::Instances,
    env: Option<&'a str>,
    associated: Option<String>,
    handles: BTreeMap<String, sdk::Handle>,
    local_keys: BTreeMap<u32, storage::Key>,
    // True for immutable Hash slots. Mutable slots require an origin
    // check on every assignment including indirect writes via aliases.
    digests: BTreeMap<u32, bool>,
    inline_calls: u32,
    inference: &'a mut inference::Inference,
    references: BTreeMap<u32, usize>,
    // Positions that are usize/isize in source even though Wasm uses u32/i32.
    pointer_words: BTreeSet<u32>,
    pointer_return: bool,
    positions: BTreeMap<u32, position::Origin>,
    capacities: heap::capacity::Tracking,
    tree_sizes: BTreeMap<u32, u32>,
    entries: BTreeMap<u32, trees::Handle>,
    // Depth per component of a zip or enumerate pair. The Wasm
    // representation remains an ordinary pair of owned words.
    tuple_refs: BTreeMap<u32, Vec<usize>>,
    aliases: BTreeMap<u32, borrows::Place>,
    guards: BTreeMap<u32, guarded::Guard>,
    heap_repairs: BTreeMap<u32, heap::priority::Guard>,
    pin_views: BTreeSet<u32>,
    loaned: BTreeSet<u32>,
    control: Vec<control::Target>,
    iterator_results: BTreeMap<u32, Expr>,
    sig: &'a Signature,
    names: BTreeMap<String, (u32, bool)>,
    // Literal arguments to a conditions group have no executable local.
    literals: BTreeMap<String, Expr>,
    // Immutable local bindings with a proven static str origin.
    static_messages: BTreeSet<u32>,
    locals: Vec<Ty>,
    expanding: BTreeSet<String>,
    spec: bool,
    responses: Vec<Ty>,
    response_names: BTreeMap<String, usize>,
    expanded_predicates: Vec<String>,
    lemmas: BTreeSet<Lemma>,
    iteration: Option<(String, u32)>,
}

pub fn methods(defs: &mut Defs, mut bodies: Vec<parse::Body>) -> Res<Vec<Method>> {
    defs.key_constructors = bodies.iter().filter_map(laws::constructor).collect();
    defs.trait_constants = constants::trait_values(defs)?;
    let mut instances = specialize::Instances::default();
    let mut schema = storage::Schema::default();
    loop {
        let domains = schema.families();
        let result = infer(defs, &bodies, &mut schema, &mut instances);
        let installed = instances.install(defs, &mut bodies);
        if !installed && schema.families() == domains {
            let methods = result?;
            schema.finish(defs);
            return Ok(methods);
        }
        // Rebuild the slots even if this pass also found a generic instance.
        // Keeping stale literal slots would let a clause observe a separate
        // location from a write through the new, broader key space.
        schema = schema.with_families();
    }
}

fn infer(
    defs: &Defs,
    bodies: &[parse::Body],
    schema: &mut storage::Schema,
    instances: &mut specialize::Instances,
) -> Res<Vec<Method>> {
    // Discover types from set, typed get and surrounding Rust expressions.
    // Retry unresolved bodies only while another method teaches us a type.
    // Never infer types from proof claims or depend on declaration order.
    let mut pending = bodies
        .iter()
        .filter(|f| defs.environments.contains_key(&f.sig.ident.to_string()))
        .collect::<Vec<_>>();
    while !pending.is_empty() {
        let known = schema.typed.len();
        pending.retain(|f| lower(f, defs, schema, instances, true).is_err());
        if known == schema.typed.len() {
            break;
        }
    }
    bodies
        .iter()
        .map(|f| lower(f, defs, schema, instances, false))
        .collect()
}

fn lower(
    f: &parse::Body,
    defs: &Defs,
    schema: &mut storage::Schema,
    instances: &mut specialize::Instances,
    discover: bool,
) -> Res<Method> {
    let mut hints = inference::Inference::default();
    loop {
        let mut scratch = schema.clone();
        let mut pending = instances.clone();
        let result = attempt(f, defs, &mut scratch, &mut pending, discover, &mut hints);
        if !hints.retry() {
            if result.is_ok() && hints.untyped_tree {
                return Err(
                    "give an empty ordered collection concrete types or insert an item".into(),
                );
            }
            if result.is_ok() && hints.untyped_sdk {
                return Err("give an empty SDK collection concrete types or insert an item".into());
            }
            if result.is_ok() && hints.untyped_vector {
                return Err("give an empty alloc vector an element type or push an item".into());
            }
            *schema = scratch;
            *instances = pending;
            return result;
        }
    }
}

fn empty_scope<'a>(
    defs: &'a Defs,
    sig: &'a Signature,
    block: &syn::Block,
    schema: &'a mut storage::Schema,
    instances: &'a mut specialize::Instances,
    inference: &'a mut inference::Inference,
) -> Scope<'a> {
    Scope {
        instances,
        defs,
        schema,
        env: None,
        associated: None,
        handles: BTreeMap::new(),
        local_keys: BTreeMap::new(),
        digests: BTreeMap::new(),
        inline_calls: 0,
        inference,
        references: BTreeMap::new(),
        pointer_words: BTreeSet::new(),
        pointer_return: false,
        positions: BTreeMap::new(),
        capacities: heap::capacity::Tracking::new(block),
        tree_sizes: BTreeMap::new(),
        entries: BTreeMap::new(),
        tuple_refs: BTreeMap::new(),
        aliases: BTreeMap::new(),
        guards: BTreeMap::new(),
        heap_repairs: BTreeMap::new(),
        pin_views: BTreeSet::new(),
        loaned: BTreeSet::new(),
        control: vec![],
        iterator_results: BTreeMap::new(),
        sig,
        names: BTreeMap::new(),
        literals: BTreeMap::new(),
        static_messages: BTreeSet::new(),
        locals: vec![],
        expanding: BTreeSet::new(),
        spec: true,
        responses: vec![],
        response_names: BTreeMap::new(),
        expanded_predicates: vec![],
        lemmas: BTreeSet::new(),
        iteration: None,
    }
}

fn attempt(
    f: &parse::Body,
    defs: &Defs,
    schema: &mut storage::Schema,
    instances: &mut specialize::Instances,
    discover: bool,
    inference: &mut inference::Inference,
) -> Res<Method> {
    let name = f.sig.ident.to_string();
    let sig = &defs.functions[&name];
    let mut scope = empty_scope(defs, sig, &f.block, schema, instances, inference);
    scope.associated = f.associated.clone();
    scope.pointer_return = defs.names.pointer_values.contains(&name);
    scope.install_env(&name);
    for ((key, ty), param) in sig.args.iter().zip(&f.sig.inputs) {
        let mutable = matches!(param, syn::FnArg::Typed(p) if matches!(&*p.pat, syn::Pat::Ident(id) if id.mutability.is_some()));
        let index = scope.bind(key, ty.clone(), mutable)?;
        // Only the account trait supplies a trusted Hash<32> parameter.
        if f.custom_auth && index == 0 {
            scope.digests.insert(index, !mutable);
        }
        if !sig.public && matches!(ty, Ty::Text(u32::MAX)) {
            scope.static_messages.insert(index);
        }
        if matches!(param, syn::FnArg::Typed(p) if defs.names.pointer_annotation(&p.ty)) {
            scope.pointer_words.insert(index);
        }
        if matches!(param, syn::FnArg::Typed(p) if matches!(&*p.ty, syn::Type::Reference(_))) {
            scope.references.insert(index, 1);
        }
    }
    let (mut rules, mut iteration) = if discover {
        (vec![], None)
    } else {
        scope.specifications(f)?
    };
    scope.spec = false;
    let mut code = vec![];
    if sig.public {
        for (i, (_, ty)) in sig.args.iter().enumerate() {
            let input = Expr::one(ty.clone(), Step::Get(i as u32));
            code.extend(Expr::call(Op::Check, vec![input], ty.clone()).code);
            code.push(Step::Set(i as u32));
        }
        // User code sees a Rust value, including when it mutates fields
        // or selects between an argument and a freshly built record.
        // Keep the checked wire arguments intact for the public spec.
        for (i, (name, ty)) in sig.args.iter().enumerate() {
            if let Some(local) = defs.record_shape(ty, true) {
                let input = Expr::one(ty.clone(), Step::Get(i as u32));
                let decoded = scope.coerce_presence(input, &local)?;
                let mutable = scope.names[name].1;
                let slot = scope.bind(name, local, mutable)?;
                if let Some(depth) = scope.references.get(&(i as u32)).copied() {
                    scope.references.insert(slot, depth);
                }
                code.extend(decoded.code);
                code.push(Step::Set(slot));
            }
        }
    }
    let output = scope.sparse_output();
    let body = scope
        .block_with_pointer(
            &f.block,
            output.as_ref().or(Some(&sig.ret)),
            scope.pointer_return,
        )
        .map_err(|e| format!("{name} {e}"))?;
    let body = if output.is_some() {
        scope.export_sparse(body)?
    } else {
        body
    };
    // The ABI input check is not a source-level write. Validate only
    // the lowered body, before scalar replacement can erase assignments.
    if scope.digests.values().any(|immutable| !immutable)
        && !scope.checked_digests(&body.code, None)
    {
        return Err(format!(
            "{name} assignment to Hash<32> expects a digest from sha256, keccak256 or __check_auth"
        ));
    }
    if f.view && !rules::pure(&body.code, defs, false, None) {
        return Err(format!(
            "view {name} can only read state and compute values"
        ));
    }
    code.extend(body.code);
    if !discover {
        // Both proof passes and the guest must see the same checked
        // instructions, including in a separately replayed traversal.
        crypto::erase_digest_views(&mut code, &mut rules, iteration.as_mut());
        if iteration.is_none() {
            format::capture_arguments(&mut code);
            scalars::lower(&mut scope.locals, sig.args.len(), &mut code, defs);
        }
    }
    Ok(Method {
        name,
        locals: scope.locals,
        code,
        rules,
        iteration,
        #[cfg(feature = "compiler")]
        sum_source: None,
    })
}

pub(super) fn path(expr: &E) -> Res<String> {
    if let E::Path(p) = expr {
        if p.qself.is_none() && p.path.segments.iter().all(|part| part.arguments.is_none()) {
            return Ok(p
                .path
                .segments
                .iter()
                .map(|p| p.ident.to_string())
                .collect::<Vec<_>>()
                .join("::"));
        }
    }
    Err("expected a name".into())
}

fn count(name: &str, n: usize, expected: usize) -> Res<()> {
    if n != expected {
        return Err(format!("{name} expects {expected} arguments, got {n}"));
    }
    Ok(())
}

impl Scope<'_> {
    fn name_slot(&mut self, id: &str, slot: u32, mutable: bool) -> Res<()> {
        if self.defs.storage.contains_key(id)
            // Contract rules have already been lowered in their own
            // scope. SDK bodies may now use the Rust local name; the
            // result marker and the shorthand dialect remain reserved.
            || id == "result" && (self.spec || self.defs.contracts.is_empty())
            // Function parameters cannot repeat a name. Inside an SDK
            // body a pattern such as Err(e) may mask the Env argument.
            // Lexical names are restored on leaving the arm or block.
            || if self.env == Some(id) {
                self.spec || self.defs.contracts.is_empty()
            } else {
                self.handles.contains_key(id)
            }
        {
            return Err(format!("reserved local {id}"));
        }
        self.names.insert(id.to_owned(), (slot, mutable));
        Ok(())
    }

    fn bind(&mut self, id: &str, ty: Ty, mutable: bool) -> Res<u32> {
        let slot = self.locals.len() as u32;
        self.name_slot(id, slot, mutable)?;
        self.locals.push(ty);
        Ok(slot)
    }

    fn bind_value(&mut self, pat: &syn::Pat, value: Expr, code: &mut Code) -> Res<()> {
        if boxed::slice_type(&value.ty) && matches!(pat, syn::Pat::Ident(_)) {
            let slot = self.locals.len() as u32;
            self.bind_value(pat, boxed::peel(value), code)?;
            self.mark_boxed_slice(slot);
            return Ok(());
        }
        if let syn::Pat::TupleStruct(p) = pat {
            if value.ty.arithmetic_wrapper().is_some() {
                let inner = word_ops::binding(&value.ty, p)?;
                return self.bind_value(inner, word_ops::raw(value), code);
            }
        }
        if matches!(pat, syn::Pat::Struct(_) | syn::Pat::TupleStruct(_))
            && self.defs.record_fields(&value.ty).is_some()
        {
            let value = self.save(value, code);
            return self.bind_record(pat, value, code, &mut BTreeSet::new());
        }
        let key = storage::Key::binding(&value, &self.local_keys);
        let digest = self.is_digest(&value);
        let parts = self.tuple_depths(&value).map(<[_]>::to_vec);
        let capacity = self.failed_box_capacity(&value);
        code.extend(value.code);
        match pat {
            syn::Pat::Ident(p) => {
                let i = self.bind(&p.ident.to_string(), value.ty, p.mutability.is_some())?;
                if let Some(depths) = parts {
                    self.tuple_refs.insert(i, depths);
                }
                if digest {
                    self.digests.insert(i, p.mutability.is_none());
                }
                if let Some(key) = key.filter(|_| p.mutability.is_none()) {
                    self.local_keys.insert(i, key);
                }
                code.push(Step::Set(i));
                if p.mutability.is_none() || matches!(self.locals[i as usize], Ty::HeapVec(_)) {
                    self.bind_capacity(i, capacity, code);
                }
            }
            syn::Pat::Wild(_) => code.push(Step::Drop),
            syn::Pat::Slice(s) => {
                let (_, n) = value.ty.array().ok_or("expected an array initializer")?;
                count("array pattern", s.elems.len(), n as usize)?;
                let slot = self.locals.len() as u32;
                self.locals.push(value.ty.clone());
                code.push(Step::Set(slot));
                let mut seen = BTreeSet::new();
                for (i, p) in s.elems.iter().enumerate() {
                    if let syn::Pat::Ident(id) = p {
                        if !seen.insert(id.ident.to_string()) {
                            return Err(format!("duplicate binding {}", id.ident));
                        }
                        let array = Expr::one(value.ty.clone(), Step::Get(slot));
                        self.bind_value(p, arrays::item(array, Expr::literal(Ty::U32, i)), code)?;
                    } else if !matches!(p, syn::Pat::Wild(_)) {
                        return Err("expected an array binding".into());
                    }
                }
            }
            syn::Pat::Tuple(t) => {
                let Ty::Tuple(fields) = &value.ty else {
                    return Err("expected tuple initializer".into());
                };
                count("tuple", t.elems.len(), fields.len())?;
                let slot = self.locals.len() as u32;
                self.locals.push(value.ty.clone());
                code.push(Step::Set(slot));
                let mut seen = BTreeSet::new();
                for (i, (p, ty)) in t.elems.iter().zip(fields).enumerate() {
                    if matches!(p, syn::Pat::Wild(_)) {
                        continue;
                    }
                    let tuple = Expr::one(value.ty.clone(), Step::Get(slot));
                    let field = Expr::call(Op::Field(i.to_string()), vec![tuple], ty.clone());
                    let depth = parts.as_ref().map_or(0, |d| d[i]);
                    if depth == 0 && matches!(p, syn::Pat::Tuple(_)) {
                        // Read this component once. Descend in source order
                        // with the same set of names as the outer tuple.
                        let field = self.save(field, code);
                        self.bind_record(p, field, code, &mut seen)?;
                        continue;
                    }
                    let mut inner = p;
                    while let syn::Pat::Reference(r) = inner {
                        inner = &r.pat;
                    }
                    let syn::Pat::Ident(id) = inner else {
                        return Err("expected tuple binding".into());
                    };
                    if !seen.insert(id.ident.to_string()) {
                        return Err(format!("duplicate binding {}", id.ident));
                    }
                    self.bind_shared(p, field, depth, code)?;
                }
            }
            _ => return Err("expected a named let binding".into()),
        }
        Ok(())
    }

    // Pointer-sized integers on wasm32v1-none are local 32-bit words.
    // They never become extra wire types in a public signature.
    fn local_type(&self, ty: &syn::Type) -> Res<Ty> {
        let resolved = conversions::projections::normalize(ty, self.defs)?;
        let ty = resolved.as_ref().unwrap_or(ty);
        if let Some(t) = conversions::local_result(ty, self.defs)? {
            return Ok(t);
        }
        match ty {
            syn::Type::Path(p)
                if p.path.is_ident("Ordering") && !self.defs.types.contains_key("Ordering") =>
            {
                Ok(Ty::Ordering)
            }
            syn::Type::Path(p)
                if p.path.is_ident("GetDisjointMutError")
                    && !self.defs.types.contains_key("GetDisjointMutError") =>
            {
                Ok(Ty::DisjointError)
            }
            syn::Type::Path(p)
                if p.path.is_ident("AddressPayload")
                    && !self.defs.types.contains_key("AddressPayload") =>
            {
                Ok(Ty::AddressPayload)
            }
            syn::Type::Path(p) if p.path.is_ident("usize") => Ok(Ty::U32),
            syn::Type::Path(p) if p.path.is_ident("isize") => Ok(Ty::I32),
            _ => storage::option_source(ty, &self.defs.names).map(|ty| ty.local(self.defs)),
        }
    }

    fn block(&mut self, b: &syn::Block, hint: Option<&Ty>) -> Res<Expr> {
        self.block_with_pointer(b, hint, false)
    }

    fn block_with_pointer(
        &mut self,
        b: &syn::Block,
        hint: Option<&Ty>,
        pointer: bool,
    ) -> Res<Expr> {
        let first_local = self.locals.len() as u32;
        let names = self.names.clone();
        let handles = self.handles.clone();
        let mut code = vec![];
        let mut tail = None;
        let loaned = self.loaned.clone();
        let mut release = BTreeMap::new();
        let mut forwarded = BTreeMap::new();
        let mut consumed = 0;
        for (i, stmt) in b.stmts.iter().enumerate() {
            for (&slot, &end) in &release {
                if i == end {
                    self.loaned.remove(&slot);
                    self.guards.remove(&slot);
                }
            }
            if i < consumed {
                continue;
            }
            let last = i + 1 == b.stmts.len();
            match stmt {
                syn::Stmt::Local(_) if self.spec => {
                    return Err("use a pure specification expression without let statements".into())
                }
                syn::Stmt::Local(local) => {
                    let base = self.locals.len() as u32;
                    if self.bind_typed_env(local, &mut code)?
                        || self.bind_typed_client(local, &mut code)?
                        || self.bind_unwrapped_cursor(local, &mut code)?
                        || self.bind_span(local, &mut code)?
                        || self.bind_heap_slice(local, &mut code)?
                        || self.bind_any_box(local, &mut code)?
                        || self.bind_scratch(local, &mut code)?
                        || self.bind_pointer(local, &mut code)?
                        || self.bind_position(local, &mut code)?
                    {
                        continue;
                    }
                    if let Some((owner, last)) =
                        self.bind_entry_handle(local, &b.stmts[i..], &mut code)?
                    {
                        self.release_after(&mut release, owner, i + last + 1);
                        continue;
                    }
                    if self.bind_pin_view(local, &mut code)?
                        || self.bind_guard(local, &mut code)?
                        || self.bind_split(local, &mut code)?
                        || self.bind_disjoint(local, &mut code)?
                    {
                        self.schedule_loans(base, &b.stmts, i, &mut release);
                        continue;
                    }
                    if self.array_bindings(local, &b.stmts, i, &mut release, &mut code)? {
                        continue;
                    }
                    if let Some((slot, last)) = self.bind_spare(local, &b.stmts[i..], &mut code)? {
                        self.release_after(&mut release, slot, i + last + 1);
                        continue;
                    }
                    if self.bind_callback(local, &b.stmts, i, &mut release, &mut code)? {
                        continue;
                    }
                    if let Some((slot, last)) =
                        self.borrow_local(local, &b.stmts[i..], &mut code)?
                    {
                        self.release_after(&mut release, slot, i + last + 1);
                        continue;
                    }
                    if self.bind_typed_digest(local, &mut code)?
                        || self.bind_shared_reference(local, &mut code)?
                    {
                        continue;
                    }
                    let (pat, annotation) = match &local.pat {
                        syn::Pat::Type(p) => (&*p.pat, Some(self.local_type(&p.ty)?)),
                        p => (p, None),
                    };
                    if let Some(t) = &annotation {
                        t.valid(self.defs)?
                    }
                    let init = local.init.as_ref().ok_or("expected a let initializer")?;
                    if let Some((_, otherwise)) = &init.diverge {
                        let base = self.locals.len() as u32;
                        self.let_else(pat, &init.expr, annotation.as_ref(), otherwise, &mut code)?;
                        self.schedule_loans(base, &b.stmts, i, &mut release);
                        continue;
                    }
                    if self.bind_cursor(pat, &init.expr, annotation.as_ref(), &mut code)? {
                        continue;
                    }
                    if self.bind_handle(pat, &init.expr, annotation.as_ref(), &mut code)? {
                        continue;
                    }
                    // An unannotated local returned directly by this block
                    // inherits its result type. Do not propagate across a
                    // possible shadowing declaration.
                    let inferred = match (pat, b.stmts[i + 1..].split_last()) {
                        (
                            syn::Pat::Ident(id),
                            Some((syn::Stmt::Expr(E::Path(ret), None), between)),
                        ) if ret.path.is_ident(&id.ident)
                            && !between.iter().any(|s| matches!(s, syn::Stmt::Local(_))) =>
                        {
                            hint
                        }
                        _ => None,
                    };
                    let rust_type = inferred.and_then(|ty| self.defs.record_shape(ty, true));
                    let expected = annotation.as_ref().or(rust_type.as_ref()).or(inferred);
                    let mut site = None;
                    let mut prior = None;
                    let mut seed = None;
                    if expected.is_none() {
                        seed = self.empty_sdk(pat, &init.expr);
                        let binding = if seed.is_some() {
                            self.inference.site(pat)
                        } else {
                            self.inference.binding(pat, &init.expr)
                        };
                        if let Some((key, known)) = binding {
                            site = Some(key);
                            prior = known;
                        }
                    }
                    let hint = expected.or(prior.as_ref()).or(seed.as_ref());
                    let (pointer, wildcard) = match &local.pat {
                        syn::Pat::Type(p) => (
                            self.pointer_annotation(&p.ty),
                            conversions::inferred_error(&p.ty),
                        ),
                        _ => (self.pointer_source(&init.expr), false),
                    };
                    let value = if matches!(&annotation, Some(Ty::Option(t)) if storage::borrowed(t))
                    {
                        if self.reference_depth(&init.expr) != 0 {
                            return Err("an Option binding requires an owned Option value".into());
                        }
                        // Keep the initializer's concrete backing length.
                        self.sdk_value_input(&init.expr, hint)?
                    } else {
                        self.initializer(&init.expr, hint, pointer, wildcard)?
                    };
                    if (seed.is_some()
                        || value.ty.primitive()
                        || value.ty.arithmetic_wrapper().is_some()
                        || matches!(value.ty, Ty::NonZero(_))
                        || matches!(
                            value.ty,
                            Ty::HeapVec(_)
                                | Ty::HeapDeque(_)
                                | Ty::HeapList(_)
                                | Ty::BinaryHeap(_)
                                | Ty::HeapMap(..)
                                | Ty::HeapSet(_)
                        ))
                        && prior.is_none()
                    {
                        if let Some(key) = site {
                            self.inference
                                .record(self.locals.len() as u32, key, &value.ty);
                        }
                    }
                    // A reference to a string literal adds a borrow to
                    // the literal's own reference, including through an
                    // inferred local such as let more = &"data".
                    let depth = if matches!(value.ty, Ty::Text(_) | Ty::BytesN(_))
                        && matches!(borrows::strip(&init.expr), E::Reference(_))
                    {
                        self.byte_source_depth(&init.expr)
                    } else {
                        self.reference_depth(&init.expr)
                    };
                    let value = match &value.ty {
                        Ty::Tuple(fields)
                            if self.borrowed_tree_pair(&init.expr)
                                || self.generated_arguments(&init.expr) =>
                        {
                            // For a named binding the slot belongs to the
                            // tuple itself. Destructuring needs a stable
                            // temporary before binding its components.
                            if matches!(pat, syn::Pat::Ident(_) | syn::Pat::Tuple(_)) {
                                self.tuple_refs
                                    .insert(self.locals.len() as u32, vec![1; fields.len()]);
                            }
                            if matches!(pat, syn::Pat::Tuple(_)) {
                                self.save(value, &mut code)
                            } else {
                                value
                            }
                        }
                        _ => value,
                    };
                    let dst = self.locals.len() as u32;
                    let capacity = self.capacity_origin(&init.expr, &value, dst);
                    if matches!(value.ty, Ty::Text(_))
                        || (annotation.is_none() && value.ty == Ty::String)
                    {
                        self.remember_message(dst, pat, &init.expr);
                    }
                    self.bind_shared(pat, value, depth, &mut code)?;
                    if matches!(pat, syn::Pat::Ident(_)) {
                        if pointer {
                            self.pointer_words.insert(dst);
                        }
                        self.bind_capacity(dst, capacity, &mut code);
                        self.remember_tree(dst, pat, &init.expr, &b.stmts[i + 1..]);
                    }
                }
                syn::Stmt::Expr(e, semi) => {
                    if let E::ForLoop(f) = e {
                        if let Some(walk) = forwarded.remove(&i) {
                            let v = self.consume_for(f, walk)?;
                            if last && semi.is_none() {
                                tail = Some(v);
                            } else {
                                code.extend(v.code);
                                code.push(Step::Drop);
                            }
                            continue;
                        }
                    }
                    if let E::MethodCall(m) = e {
                        let extra = self.adjacent_filters(m, &b.stmts[i + 1..], &mut code)?;
                        if extra != 0 {
                            consumed = i + 1 + extra;
                            continue;
                        }
                        if let Some((offset, walk)) =
                            self.forward_range(m, &b.stmts[i + 1..], &mut code)?
                        {
                            forwarded.insert(i + 1 + offset, walk);
                            continue;
                        }
                    }
                    if !last && matches!(e, E::Return(_)) {
                        return Err("unreachable statements after return".into());
                    }
                    if last && (semi.is_none() || matches!(e, E::Return(_))) {
                        tail = Some(self.initializer(e, hint, pointer, false)?);
                    } else {
                        let removed = match e {
                            E::MethodCall(m)
                                if m.method == "and_modify" || m.method == "insert_entry" =>
                            {
                                self.discard_entry(m)?
                            }
                            E::MethodCall(m)
                                if m.method == "push_mut" || m.method == "insert_mut" =>
                            {
                                self.access(e)?.map(|(_, value)| value)
                            }
                            E::MethodCall(m)
                                if matches!(
                                    m.method.to_string().as_str(),
                                    "drain" | "splice" | "extract_if"
                                ) =>
                            {
                                self.heap_range(m, None)?
                            }
                            E::MethodCall(m)
                                if m.method == "remove"
                                    || m.method == "insert"
                                        && self.tree_slot(&m.receiver).is_some() =>
                            {
                                self.mutate(m, mutation::Use::Statement)?
                            }
                            _ => None,
                        };
                        let v = match removed {
                            Some(v) => v,
                            None => self.expr(e, None)?,
                        };
                        code.extend(v.code);
                        code.push(Step::Drop);
                    }
                }
                syn::Stmt::Macro(m) => {
                    let v = self.mac(&m.mac, None)?;
                    code.extend(v.code);
                    code.push(Step::Drop);
                }
                _ => return Err("nested declarations are unsupported".into()),
            }
        }
        self.names = names;
        self.handles = handles;
        self.loaned = loaned;
        self.guards.retain(|slot, _| *slot < first_local);
        let mut value = tail.unwrap_or_else(Expr::void);
        if let Some(expected) = hint {
            value = value.expect(expected)?;
        }
        code.extend(value.code);
        Ok(Expr { ty: value.ty, code })
    }

    fn expr(&mut self, e: &E, hint: Option<&Ty>) -> Res<Expr> {
        self.initializer(e, hint, false, false)
    }

    fn initializer(
        &mut self,
        e: &E,
        hint: Option<&Ty>,
        pointer: bool,
        wildcard: bool,
    ) -> Res<Expr> {
        let e = if wildcard || pointer {
            borrows::strip(e)
        } else {
            e
        };
        self.expression_with_pointer(e, hint, pointer)
            .and_then(|v| match hint {
                None if !self.spec => match self.defs.record_shape(&v.ty, true) {
                    Some(local) => self.coerce_presence(v, &local),
                    None => Ok(v),
                },
                None => Ok(v),
                // An underscore asks for the initializer's actual error,
                // including errors of a stored result or private helper.
                Some(Ty::LocalResult(ok, _))
                    if wildcard
                        && matches!(&v.ty, Ty::LocalResult(t, _) | Ty::Result(t, _) if t == ok) =>
                {
                    Ok(v)
                }
                Some(t) => {
                    self.inference.constrain(&v, t);
                    self.coerce_presence(v, t)
                }
            })
            .map_err(|err| {
                if err.starts_with("line ") {
                    err
                } else {
                    format!("line {}: {err}", e.span().start().line)
                }
            })
    }

    fn many(&mut self, id: &str, args: &[&E], types: &[Ty]) -> Res<Vec<Expr>> {
        count(id, args.len(), types.len())?;
        args.iter()
            .zip(types)
            .map(|(e, t)| self.expr(e, Some(t)))
            .collect()
    }

    fn local(&mut self, key: &str, hint: Option<&Ty>) -> Res<Expr> {
        match key {
            "ConversionError"
                if !self.defs.types.contains_key(key) && !self.names.contains_key(key) =>
            {
                return Ok(Expr::void().array_view(conversions::CONVERSION_ERROR))
            }
            "InvokeError::Abort" if !self.defs.types.contains_key("InvokeError") => {
                return Ok(Self::invoke_abort())
            }
            "char::MAX" => return Ok(chars::literal(char::MAX)),
            "char::MIN" => return Ok(chars::literal(char::MIN)),
            "char::REPLACEMENT_CHARACTER" => {
                return Ok(chars::literal(char::REPLACEMENT_CHARACTER))
            }
            "char::MAX_LEN_UTF8" => return Ok(slices::num(4)),
            "char::MAX_LEN_UTF16" => return Ok(slices::num(2)),
            _ => {}
        }
        if let Some((_, index)) = self.iteration.as_ref().filter(|(name, _)| name == key) {
            return Ok(Expr::literal(Ty::U32, index));
        }
        if let Some(&(id, _)) = self.names.get(key) {
            self.available(id)?;
            if self.entries.contains_key(&id) {
                return Err("a BTreeMap entry cannot escape its owner".into());
            }
            if self.guards.contains_key(&id) {
                return Err(
                    "consume the guarded mutable borrow with a match, unwrap or callback".into(),
                );
            }
            if let Some(value) = self.iterator_results.get(&id) {
                return Ok(value.clone());
            }
            if hint.is_some_and(boxed::slice_type) && self.owns_boxed_slice(id) {
                return Ok(boxed::wrap(self.get(id)));
            }
            return Ok(Expr::one(self.locals[id as usize].clone(), Step::Get(id)));
        }
        if let Some(value) = self.literals.get(key) {
            return Ok(value.clone());
        }
        if let Some(value) = self.defs.trait_constants.get(key) {
            return Ok(value.clone());
        }
        if let Some((ty, e)) = self.defs.constants.get(key) {
            if self.expanding.len() >= 128 || !self.expanding.insert(key.into()) {
                return Err(format!(
                    "recursive constant {key} or more than 128 nested expansions"
                ));
            }
            let value = constants::fold(self.expr(e, Some(ty))?)?;
            self.expanding.remove(key);
            self.literals.insert(key.to_owned(), value.clone());
            return Ok(value);
        }
        // Keep the reserved result binding distinct from an unknown name.
        // The backend rejects this marker in any executable block.
        if key == "result" {
            return Ok(Expr::one(self.sig.ret.clone(), Step::Result));
        }
        if self.spec && self.slot_info(key).is_some() {
            return self.slot(key, "read", vec![]);
        }
        if let Some(id) = key
            .strip_prefix("soroban_sdk::")
            .unwrap_or(key)
            .strip_prefix("Val::")
        {
            return self.val_constant(id);
        }
        if !self.defs.types.contains_key("GetDisjointMutError") {
            if let Some(e) = slices::disjoint::error(key) {
                return Ok(e);
            }
        }
        if let Some(e) = Self::int_kind(key) {
            return Ok(e);
        }
        if !self.defs.types.contains_key("Ordering") {
            if let Some(n) = order::variant(key) {
                return Ok(order::value(n));
            }
        }
        if let Some((ty, variant)) = key.split_once("::") {
            if variant == "BITS" {
                if let Some((width, _)) = Ty::local_primitive(ty).and_then(|t| t.integer()) {
                    return Ok(Expr::literal(Ty::U32, width));
                }
            }
            if let Some(t) = Ty::local_primitive(ty)
                .filter(|t| t.integer().is_some() && matches!(variant, "MIN" | "MAX"))
            {
                let (lo, hi) = t.bounds();
                return Ok(Expr::literal(t, if variant == "MIN" { lo } else { hi }));
            }
            if let Some(Data::Enum(cases, _)) = self.defs.types.get(ty) {
                let n = cases
                    .get(variant)
                    .ok_or_else(|| format!("unknown variant {key}"))?;
                return Ok(Expr::literal(Ty::Named(ty.to_string()), n));
            }
            if let Some(Data::Union(_)) = self.defs.types.get(ty) {
                return self.call(key, vec![], hint);
            }
        }
        if matches!(key, "None" | "Option::None") {
            return outcomes::inferred_none(hint);
        }
        Err(format!("unknown value {key}"))
    }
}

impl Scope<'_> {
    fn owns(&self, qualifier: &str, method: &str) -> bool {
        self.defs.associated.get(method).is_some_and(|owner| {
            qualifier == owner || (qualifier == "Self" && self.associated.as_ref() == Some(owner))
        })
    }
}
