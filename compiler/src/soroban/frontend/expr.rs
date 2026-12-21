use super::*;
use quote::ToTokens;

fn bare(e: &E) -> bool {
    match e {
        E::Lit(syn::ExprLit {
            lit: syn::Lit::Int(n),
            ..
        }) => n.suffix().is_empty(),
        E::Unary(u) => bare(&u.expr),
        E::Paren(e) => bare(&e.expr),
        // A generic get(...).unwrap_or(0) takes its type from the
        // surrounding expression just like the unsuffixed fallback.
        E::MethodCall(m) if m.method == "unwrap_or" && m.args.len() == 1 => {
            matches!(&*m.receiver, E::MethodCall(get) if get.method == "get" && get.turbofish.is_none())
                && bare(&m.args[0])
        }
        _ => false,
    }
}

pub(super) fn loop_bound(attrs: &[syn::Attribute]) -> Res<Option<u32>> {
    match attrs {
        [] => Ok(None),
        [a] if a.path().is_ident("bounded") => {
            let n = a
                .parse_args::<syn::LitInt>()
                .and_then(|n| n.base10_parse::<u32>())
                .map_err(|_| "expected #[bounded(N)]")?;
            if n > 64 {
                return Err("a verified loop bound cannot exceed 64".into());
            }
            Ok(Some(n))
        }
        _ => Err("only #[bounded(N)] is supported on loops".into()),
    }
}

fn cost(code: &Code) -> usize {
    code.iter()
        .map(|s| match s {
            Step::If(a, b) | Step::While(a, b) => 1 + cost(a) + cost(b),
            _ => 1,
        })
        .sum()
}

/// The guard after the last iteration is also emitted in unverified
/// builds. Exceeding the limit aborts the call instead of truncating it.
pub(super) fn bounded(test: Code, body: Code, n: Option<u32>) -> Res<Code> {
    let Some(limit) = n else {
        return Ok(vec![Step::While(test, body)]);
    };
    if (cost(&test) + cost(&body) + 4) * (limit as usize + 1) > 16_384 {
        return Err("bounded loop expands to too many instructions".into());
    }
    let mut tail = test.clone();
    let fail = Expr::call(Op::Assert, vec![Expr::literal(Ty::Bool, 0)], Ty::Void);
    tail.push(Step::If(fail.code, Expr::void().code));
    for _ in 0..limit {
        let mut step = body.clone();
        step.push(Step::Drop);
        step.extend(tail);
        tail = test.clone();
        tail.push(Step::If(step, Expr::void().code));
    }
    Ok(tail)
}

fn literal(l: &syn::Lit, negative: bool, hint: Option<&Ty>, sdk: bool) -> Res<Expr> {
    match l {
        syn::Lit::Int(n) => {
            let ty = if !n.suffix().is_empty() {
                Ty::simple(n.suffix()).ok_or("unknown integer suffix")?
            } else {
                hint.filter(|t| t.integer().is_some())
                    .cloned()
                    .unwrap_or(if sdk || negative { Ty::I32 } else { Ty::U32 })
            };
            let s = format!("{}{}", if negative { "-" } else { "" }, n.base10_digits());
            Ok(Expr::literal(ty.clone(), number(&ty, &s)?))
        }
        syn::Lit::Bool(b) if !negative => Ok(Expr::literal(Ty::Bool, u8::from(b.value()))),
        syn::Lit::Str(s) if !negative => {
            let ty = if hint == Some(&Ty::Symbol) {
                symbol(&s.value())?;
                Ty::Symbol
            } else {
                Ty::String
            };
            Ok(Expr::call(Op::Data(s.value().into_bytes()), vec![], ty))
        }
        syn::Lit::ByteStr(s) if !negative => Ok(Expr::call(
            Op::Data(s.value()),
            vec![],
            Ty::BytesN(s.value().len() as u32),
        )),
        _ => Err("unsupported literal".into()),
    }
}

pub(super) fn branch(test: Expr, yes: Expr, no: Expr) -> Res<Expr> {
    let no = no.expect(&yes.ty)?;
    let mut code = test.expect(&Ty::Bool)?.code;
    code.push(Step::If(yes.code, no.code));
    Ok(Expr { ty: yes.ty, code })
}

impl Scope<'_> {
    // Evaluate once, even when a test and a subsequent extraction both
    // need the result of a host call or a stateful helper.
    pub(super) fn save(&mut self, value: Expr, code: &mut Code) -> Expr {
        let slot = self.locals.len() as u32;
        self.locals.push(value.ty.clone());
        code.extend(value.code);
        code.push(Step::Set(slot));
        Expr::one(value.ty, Step::Get(slot))
    }

    fn propagate(&mut self, operand: &E) -> Res<Expr> {
        let mut code = vec![];
        let input = self.expr(operand, None)?;
        let value = self.save(input, &mut code);
        let ret = self.sig.ret.clone();
        let (inner, failure) = match (&value.ty, &ret) {
            (Ty::Option(t), Ty::Option(_)) => (t, Expr::literal(ret.clone(), 0)),
            (Ty::Result(t, e), Ty::Result(_, err)) if e == err => {
                let error = Expr::call(Op::UnwrapError, vec![value.clone()], *e.clone());
                (t, Expr::call(Op::Failure, vec![error], ret.clone()))
            }
            _ => {
                return Err("? needs an Option return or a Result with the same error type".into())
            }
        };
        let ty = *inner.clone();
        let mut stop = failure.code;
        stop.push(Step::Return);
        code.extend(Expr::call(Op::IsSome, vec![value.clone()], Ty::Bool).code);
        code.push(Step::If(Expr::void().code, stop));
        code.push(Step::Drop);
        code.extend(Expr::call(Op::Unwrap, vec![value], ty.clone()).code);
        Ok(Expr { ty, code })
    }

    pub(super) fn arithmetic(&self, op: &str, left: Expr, right: Expr) -> Res<Expr> {
        let ty = left.ty.clone();
        let shift = matches!(op, "<<" | ">>");
        let right = right.expect(if shift { &Ty::U32 } else { &ty })?;
        let ret = match op {
            "==" | "!=" => Ty::Bool,
            "<" | ">" | "<=" | ">=" if ty.integer().is_some() => Ty::Bool,
            "min" | "max" | "rem_euclid" | "+" | "-" | "*" | "/" | "%" | "<<" | ">>" | "&"
            | "|" | "^"
                if ty.integer().is_some() =>
            {
                ty
            }
            "&&" => return branch(left, right, Expr::literal(Ty::Bool, 0)),
            "||" => return branch(left, Expr::literal(Ty::Bool, 1), right),
            _ => return Err(format!("invalid operation {op} for {ty:?}")),
        };
        Ok(Expr::call(
            Op::Arithmetic(op.into()),
            vec![left, right],
            ret,
        ))
    }

    fn binary(&mut self, e: &syn::ExprBinary, hint: Option<&Ty>) -> Res<Expr> {
        let op = e.op.to_token_stream().to_string();
        if let Some(op) = op
            .strip_suffix('=')
            .filter(|s| !matches!(*s, "<" | ">" | "!" | "="))
        {
            return self.assign(&e.left, &e.right, Some(op));
        }
        let shift = matches!(op.as_str(), "<<" | ">>");
        let hint = hint.filter(|t| t.integer().is_some());
        let (left, right) = if bare(&e.left) && !bare(&e.right) && !shift {
            let right = self.expr(&e.right, hint)?;
            (self.expr(&e.left, Some(&right.ty))?, right)
        } else {
            let left = self.expr(&e.left, hint)?;
            let right = self.expr(&e.right, Some(if shift { &Ty::U32 } else { &left.ty }))?;
            (left, right)
        };
        self.arithmetic(&op, left, right)
    }

    fn structure(&mut self, e: &syn::ExprStruct) -> Res<Expr> {
        let key = e
            .path
            .get_ident()
            .ok_or("expected a struct name")?
            .to_string();
        let Some(Data::Struct(fields)) = self.defs.types.get(&key) else {
            return Err(format!("unknown struct {key}"));
        };
        let mut names = vec![];
        let mut values = vec![];
        for field in &e.fields {
            let id = field.member.to_token_stream().to_string();
            let t = fields
                .iter()
                .find(|(k, _)| k == &id)
                .ok_or_else(|| format!("unknown field {id}"))?;
            if names.contains(&id) {
                return Err(format!("duplicate field {id}"));
            }
            names.push(id);
            values.push(self.expr(&field.expr, Some(&t.1))?);
        }
        if let Some(rest) = &e.rest {
            let base = self.expr(rest, Some(&Ty::Named(key.clone())))?;
            if !matches!(base.code.as_slice(), [Step::Get(_)]) {
                return Err("bind the struct update base to a local first".into());
            }
            for (id, t) in fields {
                if !names.contains(id) {
                    names.push(id.clone());
                    values.push(Expr::call(
                        Op::Field(id.clone()),
                        vec![base.clone()],
                        t.clone(),
                    ));
                }
            }
        }
        count(&key, names.len(), fields.len())?;
        Ok(Expr::call(Op::Pack(names), values, Ty::Named(key)))
    }

    fn field(&mut self, e: &syn::ExprField) -> Res<Expr> {
        let v = self.expr(&e.base, None)?;
        self.project(v, e.member.to_token_stream().to_string())
    }

    pub(super) fn expression(&mut self, e: &E, hint: Option<&Ty>) -> Res<Expr> {
        match e {
            E::Path(_) => self.local(&path(e)?, hint),
            E::Paren(p) => self.expr(&p.expr, hint),
            E::Reference(r) if r.mutability.is_none() => self.expr(&r.expr, hint),
            E::Lit(v) => literal(&v.lit, false, hint, self.defs.contract.is_some()),
            E::Repeat(_) | E::Array(_) => self.array_literal("bytesn", e, hint),
            E::Unary(u) => match u.op {
                syn::UnOp::Neg(_) => {
                    if let E::Lit(l) = &*u.expr {
                        return literal(&l.lit, true, hint, self.defs.contract.is_some());
                    }
                    let v = self.expr(&u.expr, hint)?;
                    self.arithmetic("-", Expr::literal(v.ty.clone(), 0), v)
                }
                syn::UnOp::Not(_) => {
                    let v = self.expression(&u.expr, hint)?;
                    if v.ty.primitive() {
                        let ones = if v.ty.integer().unwrap().1 {
                            "-1".into()
                        } else {
                            v.ty.bounds().1
                        };
                        let mask = Expr::literal(v.ty.clone(), ones);
                        return self.arithmetic("^", v, mask);
                    }
                    self.arithmetic("==", v, Expr::literal(Ty::Bool, 0))
                }
                syn::UnOp::Deref(_) if matches!(&*u.expr, E::MethodCall(m) if m.method == "as_val" || m.method == "as_bytes" || m.method == "as_u256") => {
                    self.expr(&u.expr, hint)
                }
                _ => Err("unsupported unary operator".into()),
            },
            E::Binary(b) => self.binary(b, hint),
            E::Cast(c) => {
                // The SDK uses u8 for local byte operations. Soroban carries
                // a byte as a U32Val. A Rust cast keeps the low eight bits.
                if matches!(c.ty.as_ref(),syn::Type::Path(p) if p.path.is_ident("u8")) {
                    let v = self.expression(&c.expr, None)?;
                    let low = if v.ty.primitive() && v.ty != Ty::U32 {
                        Expr::call(Op::IntCast, vec![v], Ty::U32)
                    } else {
                        v
                    };
                    return self.arithmetic("&", low, Expr::literal(Ty::U32, 255));
                }
                let ty = self.defs.names.parse(&c.ty)?;
                ty.valid(self.defs)?;
                let v = self.expr(&c.expr, None)?;
                if ty == Ty::Val {
                    return v.expect(&ty);
                }
                if !((v.ty.integer().is_some() && ty.integer().is_some())
                    || v.ty == Ty::Val
                    || matches!(
                        (&v.ty, &ty),
                        (Ty::Bytes | Ty::BytesN(_), Ty::BytesN(_) | Ty::Bytes)
                    ))
                {
                    return Err(format!("invalid conversion from {:?} to {ty:?}", v.ty));
                }
                // Only a primitive Rust `as` cast discards high bits. Host
                // conversions and wide SDK types retain their range checks.
                let op = if v.ty.primitive() && ty.primitive() {
                    let (from, negative) = v.ty.integer().unwrap();
                    let (to, signed) = ty.integer().unwrap();
                    if from > to || (negative != signed && (negative || from == to)) {
                        Op::IntCast
                    } else {
                        Op::Convert
                    }
                } else {
                    Op::Convert
                };
                Ok(Expr::call(op, vec![v], ty))
            }
            E::Tuple(t) if t.elems.is_empty() => Ok(Expr::void()),
            E::Tuple(t) if t.elems.len() <= 12 => {
                let args = t
                    .elems
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        self.expr(
                            e,
                            match hint {
                                Some(Ty::Tuple(ts)) => ts.get(i),
                                _ => None,
                            },
                        )
                    })
                    .collect::<Res<Vec<_>>>()?;
                let ty = Ty::Tuple(args.iter().map(|a| a.ty.clone()).collect());
                Ok(Expr::call(Op::Pack(vec![]), args, ty))
            }
            E::Struct(s) => self.structure(s),
            E::Field(f) => self.field(f),
            E::Block(b) => self.block(&b.block, hint),
            E::Call(c) => self.call(&path(&c.func)?, c.args.iter().collect(), hint),
            E::MethodCall(m) => {
                if let Some(v) = self.sdk_method(m, hint)? {
                    return Ok(v);
                }
                let args = m.args.iter().collect();
                let id = m.method.to_string();
                if let Ok(key) = path(&m.receiver) {
                    if self.slot_info(&key).is_some() {
                        return self.slot(&key, &id, args);
                    }
                }
                let operand = match id.as_str() {
                    "min" | "max" if bare(&m.receiver) => hint.filter(|t| t.integer().is_some()),
                    _ => None,
                };
                let receiver = self.expr(&m.receiver, operand)?;
                if self.defs.contract.is_some()
                    && !self.spec
                    && mutation::updates(&receiver.ty, &id)
                {
                    return self.temporary_update(m, receiver, &id);
                }
                self.method(receiver, &id, args, hint)
            }
            E::Index(ix) => {
                if let Some(domain) = self.domain(ix) {
                    let ty = match hint {
                        Some(Ty::Option(t)) => Some(&**t),
                        _ => None,
                    };
                    return self.read_storage(domain, &ix.index, ty);
                }
                if self.spec {
                    if let Ok(key) = path(&ix.expr) {
                        if self.slot_info(&key).is_some() {
                            return self.slot(&key, "read", vec![&ix.index]);
                        }
                    }
                }
                let v = self.expr(&ix.expr, None)?;
                self.method(v, "get_unchecked", vec![&ix.index], hint)
            }
            E::If(stmt) => {
                if let E::Let(pattern) = &*stmt.cond {
                    // Use the match lowering for single evaluation and
                    // branch-local bindings, including shadowed outer names.
                    let syn::ExprLet { pat, expr, .. } = pattern;
                    let yes = &stmt.then_branch;
                    let no = match &stmt.else_branch {
                        Some((_, value)) => quote::quote!(#value),
                        None => quote::quote!({}),
                    };
                    return self.pattern(
                        &syn::parse_quote!(match (#expr) { #pat => #yes, _ => #no }),
                        hint,
                    );
                }
                let test = self.expr(&stmt.cond, Some(&Ty::Bool))?;
                if hint.is_none() {
                    if let ([syn::Stmt::Expr(first, None)], Some((_, second))) =
                        (stmt.then_branch.stmts.as_slice(), &stmt.else_branch)
                    {
                        if bare(first) {
                            let no = self.expr(second, None)?;
                            let yes = self.expr(first, Some(&no.ty))?;
                            return branch(test, yes, no);
                        }
                    }
                }
                let yes = self.block(&stmt.then_branch, hint)?;
                let no = match &stmt.else_branch {
                    Some((_, e)) => self.expr(e, Some(&yes.ty))?,
                    None => Expr::void(),
                };
                branch(test, yes, no)
            }
            E::Match(m) => self.pattern(m, hint),
            E::Assign(a) => self.assign(&a.left, &a.right, None),
            E::While(w) if w.label.is_none() => {
                let test = self.expr(&w.cond, Some(&Ty::Bool))?;
                let body = self.block(&w.body, Some(&Ty::Void))?;
                Ok(Expr {
                    ty: Ty::Void,
                    code: bounded(test.code, body.code, loop_bound(&w.attrs)?)?,
                })
            }
            E::ForLoop(f) => self.for_loop(f),
            E::Try(t) if !self.spec => self.propagate(&t.expr),
            E::Return(r) if !self.spec => {
                let mut v = match &r.expr {
                    Some(e) => self.expr(e, Some(&self.sig.ret))?,
                    None => Expr::void().expect(&self.sig.ret)?,
                };
                v.code.push(Step::Return);
                v.ty = hint.cloned().unwrap_or(Ty::Void);
                Ok(v)
            }
            E::Macro(m) => self.mac(&m.mac, hint),
            _ => Err("unsupported expression in Soroban contract".into()),
        }
    }

    /// Resolve a collection element without evaluating the collection again.
    /// Map entries use the host's key order and share a single index.
    fn item(container: Expr, index: Expr) -> Res<Expr> {
        let read = |name: &str, ty: &Ty| {
            Expr::call(
                Op::Host(name.into()),
                vec![container.clone(), index.clone()],
                ty.clone(),
            )
        };
        match &container.ty {
            Ty::Vec(t) => Ok(read("vec_get", t)),
            Ty::Bytes | Ty::BytesN(_) => Ok(read("bytes_get", &Ty::U32)),
            Ty::Map(key, value) => Ok(Expr::call(
                Op::Pack(vec![]),
                vec![read("map_key_by_pos", key), read("map_val_by_pos", value)],
                Ty::Tuple(vec![*key.clone(), *value.clone()]),
            )),
            _ => Err("iteration requires a vector, map or bytes".into()),
        }
    }

    fn for_loop(&mut self, f: &syn::ExprForLoop) -> Res<Expr> {
        let names = self.names.clone();
        let mut code = vec![];
        let mut body = vec![];
        let mut limit = loop_bound(&f.attrs)?;
        let (id, initial, end) = match (&*f.pat, &*f.expr) {
            (
                syn::Pat::Ident(i),
                E::Range(syn::ExprRange {
                    start: Some(start),
                    end: Some(end),
                    limits: syn::RangeLimits::HalfOpen(_),
                    ..
                }),
            ) => {
                let initial = self.expr(start, Some(&Ty::U32))?;
                let end_expr = self.expr(end, Some(&Ty::U32))?;
                let id = self.bind(&i.ident.to_string(), Ty::U32, false)?;
                limit = limit.or_else(|| {
                    let n = unsigned(end).ok()?.saturating_sub(unsigned(start).ok()?);
                    (n <= 64).then_some(n)
                });
                (id, initial, end_expr)
            }
            (pat, E::MethodCall(m))
                if matches!(
                    m.method.to_string().as_str(),
                    "iter" | "try_iter" | "into_try_iter"
                ) && m.args.is_empty()
                    && m.turbofish.is_none() =>
            {
                let source = self.expr(&m.receiver, None)?;
                let saved = self.locals.len() as u32;
                self.locals.push(source.ty.clone());
                code.extend(source.code);
                code.push(Step::Set(saved));
                let collection = Expr::one(source.ty, Step::Get(saved));
                let id = self.locals.len() as u32;
                self.locals.push(Ty::U32);
                let index = Expr::one(Ty::U32, Step::Get(id));
                if m.method == "iter" {
                    self.bind_value(pat, Self::item(collection.clone(), index)?, &mut body)?;
                } else {
                    self.bind_try_item(pat, collection.clone(), index, &mut body)?;
                }
                let end = self.method(collection, "len", vec![], Some(&Ty::U32))?;
                (id, Expr::literal(Ty::U32, 0), end)
            }
            _ => {
                return Err("expected for i in start..end or for item in collection.iter()".into())
            }
        };
        let bound = self.locals.len() as u32;
        self.locals.push(Ty::U32);
        code.extend(initial.code);
        code.push(Step::Set(id));
        code.extend(end.code);
        code.push(Step::Set(bound));
        let index = Expr::one(Ty::U32, Step::Get(id));
        let check = self.arithmetic("<", index.clone(), Expr::one(Ty::U32, Step::Get(bound)))?;
        body.extend(self.block(&f.body, Some(&Ty::Void))?.code);
        body.push(Step::Drop);
        body.extend(self.arithmetic("+", index, Expr::literal(Ty::U32, 1))?.code);
        body.push(Step::Set(id));
        body.extend(Expr::void().code);
        self.names = names;
        code.extend(bounded(check.code, body, limit)?);
        Ok(Expr { ty: Ty::Void, code })
    }
}
