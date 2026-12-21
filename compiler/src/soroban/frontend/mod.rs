//! Type-check expressions, resolve effects and assign Wasm local indices.
mod assignment;
mod bytes;
mod calls;
mod collections;
mod conditions;
mod crypto;
mod curves;
mod deploy;
mod diagnostics;
mod expr;
mod fallible;
mod iteration;
mod mutation;
mod numbers;
mod pattern;
mod prng;
mod rules;
pub(super) use rules::rule_shape;
mod sdk;
mod storage;
use super::*;
use syn::spanned::Spanned;
type E = syn::Expr;
type Args<'a> = Vec<&'a E>;

struct Scope<'a> {
    defs: &'a Defs,
    schema: &'a mut storage::Schema,
    env: Option<&'a str>,
    associated: bool,
    handles: BTreeMap<String, sdk::Handle>,
    local_keys: BTreeMap<u32, storage::Key>,
    digests: BTreeSet<u32>,
    iterator_results: BTreeMap<u32, Expr>,
    sig: &'a Signature,
    names: BTreeMap<String, (u32, bool)>,
    // Literal arguments to a conditions group have no executable local.
    literals: BTreeMap<String, Expr>,
    locals: Vec<Ty>,
    expanding: BTreeSet<String>,
    spec: bool,
    responses: Vec<Ty>,
    iteration: Option<(String, u32)>,
}

pub fn methods(defs: &mut Defs, bodies: &[parse::Body]) -> Res<Vec<Method>> {
    let mut schema = storage::Schema::default();
    loop {
        let domains = schema.symbol_maps.len();
        let result = infer(defs, bodies, &mut schema);
        if schema.symbol_maps.len() == domains {
            let methods = result?;
            schema.finish(defs);
            return Ok(methods);
        }
        // A dynamic Symbol makes every Symbol in that domain potentially
        // alias. Recompute earlier bindings using the shared wire key.
        schema = schema.with_symbol_maps();
    }
}

fn infer(defs: &Defs, bodies: &[parse::Body], schema: &mut storage::Schema) -> Res<Vec<Method>> {
    // Discover types from set, typed get and surrounding Rust expressions.
    // Retry unresolved bodies only while another method teaches us a type.
    // Never infer types from proof claims or depend on declaration order.
    let mut pending = bodies
        .iter()
        .filter(|f| defs.environments.contains_key(&f.sig.ident.to_string()))
        .collect::<Vec<_>>();
    while !pending.is_empty() {
        let known = schema.typed.len();
        pending.retain(|f| lower(f, defs, schema, true).is_err());
        if known == schema.typed.len() {
            break;
        }
    }
    bodies
        .iter()
        .map(|f| lower(f, defs, schema, false))
        .collect()
}

fn lower(
    f: &parse::Body,
    defs: &Defs,
    schema: &mut storage::Schema,
    discover: bool,
) -> Res<Method> {
    let name = f.sig.ident.to_string();
    let sig = &defs.functions[&name];
    let mut scope = Scope {
        defs,
        schema,
        env: defs.environments.get(&name).map(String::as_str),
        associated: f.associated,
        handles: BTreeMap::new(),
        local_keys: BTreeMap::new(),
        digests: BTreeSet::new(),
        iterator_results: BTreeMap::new(),
        sig,
        names: BTreeMap::new(),
        literals: BTreeMap::new(),
        locals: vec![],
        expanding: BTreeSet::new(),
        spec: true,
        responses: vec![],
        iteration: None,
    };
    for (key, ty) in &sig.args {
        scope.bind(key, ty.clone(), false)?;
    }
    // Only the SDK account trait gives the first non-Env argument a trusted
    // Hash<32> source type. A normal BytesN<32> parameter has no provenance.
    if f.custom_auth {
        scope.digests.insert(0);
    }
    let (rules, iteration) = if discover {
        (vec![], None)
    } else {
        scope.specifications(f)?
    };
    scope.spec = false;
    let body = scope
        .block(&f.block, Some(&sig.ret))
        .map_err(|e| format!("{name} {e}"))?;
    if f.view && !rules::pure(&body.code, defs, false, true) {
        return Err(format!(
            "view {name} can only read state and compute values"
        ));
    }
    let mut code = vec![];
    if sig.public {
        for (i, (_, ty)) in sig.args.iter().enumerate() {
            let input = Expr::one(ty.clone(), Step::Get(i as u32));
            code.extend(Expr::call(Op::Check, vec![input], ty.clone()).code);
            code.push(Step::Set(i as u32));
        }
    }
    code.extend(body.code);
    Ok(Method {
        name,
        locals: scope.locals,
        code,
        rules,
        iteration,
    })
}

fn path(expr: &E) -> Res<String> {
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
    fn bind(&mut self, id: &str, ty: Ty, mutable: bool) -> Res<u32> {
        if self.defs.storage.contains_key(id)
            || id == "result"
            || self.env == Some(id)
            || self.handles.contains_key(id)
        {
            return Err(format!("reserved local {id}"));
        }
        let slot = self.locals.len() as u32;
        self.names.insert(id.to_owned(), (slot, mutable));
        self.locals.push(ty);
        Ok(slot)
    }

    fn bind_value(&mut self, pat: &syn::Pat, value: Expr, code: &mut Code) -> Res<()> {
        let key = storage::Key::binding(&value, &self.local_keys);
        let digest = self.is_digest(&value);
        code.extend(value.code);
        match pat {
            syn::Pat::Ident(p) => {
                let i = self.bind(&p.ident.to_string(), value.ty, p.mutability.is_some())?;
                if digest && p.mutability.is_none() {
                    self.digests.insert(i);
                }
                if let Some(key) = key.filter(|_| p.mutability.is_none()) {
                    self.local_keys.insert(i, key);
                }
                code.push(Step::Set(i));
            }
            syn::Pat::Wild(_) => code.push(Step::Drop),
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
                    if let syn::Pat::Ident(id) = p {
                        if !seen.insert(id.ident.to_string()) {
                            return Err(format!("duplicate binding {}", id.ident));
                        }
                        let tuple = Expr::one(value.ty.clone(), Step::Get(slot));
                        code.extend(
                            Expr::call(Op::Field(i.to_string()), vec![tuple], ty.clone()).code,
                        );
                        code.push(Step::Set(self.bind(
                            &id.ident.to_string(),
                            ty.clone(),
                            id.mutability.is_some(),
                        )?));
                    } else if !matches!(p, syn::Pat::Wild(_)) {
                        return Err("expected tuple binding".into());
                    }
                }
            }
            _ => return Err("expected a named let binding".into()),
        }
        Ok(())
    }

    fn block(&mut self, b: &syn::Block, hint: Option<&Ty>) -> Res<Expr> {
        let names = self.names.clone();
        let handles = self.handles.clone();
        let mut code = vec![];
        let mut tail = None;
        for (i, stmt) in b.stmts.iter().enumerate() {
            let last = i + 1 == b.stmts.len();
            match stmt {
                syn::Stmt::Local(local) => {
                    let (pat, annotation) = match &local.pat {
                        syn::Pat::Type(p) => (&*p.pat, Some(self.defs.names.parse(&p.ty)?)),
                        p => (p, None),
                    };
                    if let Some(t) = &annotation {
                        t.valid(self.defs)?
                    }
                    let init = local.init.as_ref().ok_or("expected a let initializer")?;
                    if let Some((_, otherwise)) = &init.diverge {
                        let value = self.expr(&init.expr, annotation.as_ref())?;
                        self.let_else(pat, value, otherwise, &mut code)?;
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
                    let value = self.expr(&init.expr, annotation.as_ref().or(inferred))?;
                    self.bind_value(pat, value, &mut code)?;
                }
                syn::Stmt::Expr(e, semi) => {
                    if !last && matches!(e, E::Return(_)) {
                        return Err("unreachable statements after return".into());
                    }
                    if last && (semi.is_none() || matches!(e, E::Return(_))) {
                        tail = Some(self.expr(e, hint)?);
                    } else {
                        let removed = match e {
                            E::MethodCall(m) if m.method == "remove" => {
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
        let mut value = tail.unwrap_or_else(Expr::void);
        if let Some(expected) = hint {
            value = value.expect(expected)?;
        }
        code.extend(value.code);
        Ok(Expr { ty: value.ty, code })
    }

    fn expr(&mut self, e: &E, hint: Option<&Ty>) -> Res<Expr> {
        self.expression(e, hint)
            .and_then(|v| match hint {
                None => Ok(v),
                Some(t) => v.expect(t),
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
        if let Some((_, index)) = self.iteration.as_ref().filter(|(name, _)| name == key) {
            return Ok(Expr::literal(Ty::U32, index));
        }
        if let Some(&(id, _)) = self.names.get(key) {
            if let Some(value) = self.iterator_results.get(&id) {
                return Ok(value.clone());
            }
            return Ok(Expr::one(self.locals[id as usize].clone(), Step::Get(id)));
        }
        if let Some(value) = self.literals.get(key) {
            return Ok(value.clone());
        }
        if let Some((ty, e)) = self.defs.constants.get(key) {
            if !self.expanding.insert(key.into()) {
                return Err(format!("recursive constant {key}"));
            }
            let value = self.expr(e, Some(ty))?;
            self.expanding.remove(key);
            if !matches!(
                value.code.as_slice(),
                [Step::Call(Call {
                    op: Op::Literal(_) | Op::Data(_),
                    ..
                })]
            ) {
                return Err("constants must be literals".into());
            }
            return Ok(value);
        }
        if key == "None" && matches!(hint, Some(Ty::Option(_))) {
            return Ok(Expr::literal(hint.unwrap().clone(), 0));
        }
        // Keep the reserved result binding distinct from an unknown name.
        // The backend rejects this marker in any executable block.
        if key == "result" {
            return Ok(Expr::one(self.sig.ret.clone(), Step::Result));
        }
        if self.spec && self.slot_info(key).is_some() {
            return self.slot(key, "read", vec![]);
        }
        if let Some((ty, variant)) = key.split_once("::") {
            if variant == "BITS" {
                if let Some((width, _)) = Ty::simple(ty).and_then(|t| t.integer()) {
                    return Ok(Expr::literal(Ty::U32, width));
                }
            }
            if let Some(t) =
                Ty::simple(ty).filter(|t| t.integer().is_some() && matches!(variant, "MIN" | "MAX"))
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
        Err(format!("unknown value {key}"))
    }
}
