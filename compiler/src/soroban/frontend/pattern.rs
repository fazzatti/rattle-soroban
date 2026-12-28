//! Patterns evaluate their scrutinee once. Payloads are read only after
//! matching their enclosing tag. A failed guard continues in source order.
mod borrowed;
mod dispatch;
mod local;
mod prng_bound;
mod product;
mod ranges;
use super::*;
use expr::{branch, select};
use quote::ToTokens;
use syn::Pat;

// Keep one decision at each constructor depth. A flat case list cannot
// distinguish Ok(Ok(_)) from all of Ok(_).
#[derive(PartialEq)]
enum Case {
    Variant(String, usize),
    Integer(Box<ranges::Span>),
    Partial(String),
}
type Pattern = Vec<Case>;

enum ArmBody<'a> {
    Ready(Expr),
    Integer(Code, &'a E),
    Missing(Code),
}

// Only defer literals that are independent of the pattern's scope.
// flexible() alone also accepts a block with preceding effects, and
// expr::bare() alone can denote a storage lookup with an integer default.
fn arm_integer(e: &E) -> bool {
    match e {
        E::Lit(l) => matches!(l.lit, syn::Lit::Int(_) | syn::Lit::Byte(_)),
        E::Paren(p) => arm_integer(&p.expr),
        E::Unary(u) if matches!(u.op, syn::UnOp::Neg(_)) => arm_integer(&u.expr),
        E::Block(b) if b.label.is_none() => {
            matches!(b.block.stmts.as_slice(), [syn::Stmt::Expr(t, None)] if arm_integer(t))
        }
        _ => false,
    }
}

fn exhaustive(paths: &[&[Case]]) -> bool {
    if paths.iter().any(|p| p.is_empty()) {
        return true;
    }
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    let mut n = 0;
    let mut spans = vec![];
    for path in paths {
        match &path[0] {
            Case::Variant(key, count) => {
                n = *count;
                groups.entry(key).or_default().push(&path[1..]);
            }
            Case::Integer(interval) => spans.push(&**interval),
            Case::Partial(_) => {}
        }
    }
    (n > 0 && groups.len() == n && groups.values().all(|g| exhaustive(g))) || ranges::covers(spans)
}

// Expand nested alternatives without multiplying the body. Limit the
// cross-product before cloning another partial pattern.
struct Next {
    alternatives: Option<Vec<Pat>>,
    replacement: Option<Pat>,
}

impl syn::visit_mut::VisitMut for Next {
    fn visit_pat_mut(&mut self, pat: &mut Pat) {
        use syn::visit_mut::visit_pat_mut;
        if self.alternatives.is_some() {
            return;
        }
        if let Pat::Or(p) = pat {
            if let Some(choice) = self.replacement.take() {
                *pat = choice;
                self.alternatives = Some(vec![]);
            } else {
                self.alternatives = Some(p.cases.iter().cloned().collect());
            }
            return;
        }
        visit_pat_mut(self, pat);
    }
}

fn alternatives(pattern: &Pat) -> Res<Vec<Pat>> {
    use syn::visit_mut::VisitMut;
    let mut pending = vec![pattern.clone()];
    let mut out = vec![];
    while let Some(mut p) = pending.pop() {
        let mut next = Next {
            alternatives: None,
            replacement: None,
        };
        next.visit_pat_mut(&mut p);
        if let Some(choices) = next.alternatives.take() {
            if out.len() + pending.len() + choices.len() > 64 {
                return Err("a pattern supports at most 64 alternatives".into());
            }
            for choice in choices.into_iter().rev() {
                let mut copy = p.clone();
                next.alternatives = None;
                next.replacement = Some(choice);
                next.visit_pat_mut(&mut copy);
                pending.push(copy);
            }
        } else {
            out.push(p);
        }
    }
    Ok(out)
}

type Bindings = BTreeMap<String, (u32, bool)>;

pub(super) fn append(mut code: Code, out: Expr) -> Expr {
    code.extend(out.code);
    Expr { code, ty: out.ty }
}

fn flag(test: bool) -> Expr {
    Expr::literal(Ty::Bool, u8::from(test))
}

fn then(test: Expr, success: Expr) -> Expr {
    select(test, success, flag(false))
}

impl Scope<'_> {
    pub(super) fn matches(&mut self, m: &syn::Macro) -> Res<Expr> {
        let (value, pat, guard) = m
            .parse_body_with(|input: syn::parse::ParseStream| {
                let value = input.parse::<E>()?;
                input.parse::<syn::Token![,]>()?;
                let pat = input.call(Pat::parse_multi_with_leading_vert)?;
                let guard = if input.parse::<Option<syn::Token![if]>>()?.is_some() {
                    let cond = input.parse::<E>()?;
                    quote::quote!(if #cond)
                } else {
                    quote::quote!()
                };
                input.parse::<Option<syn::Token![,]>>()?;
                Ok((value, pat, guard))
            })
            .map_err(|_| "expected matches!(value, pattern)")?;
        self.pattern(
            &syn::parse_quote!(match (#value) { #pat #guard => true, _=>false }),
            Some(&Ty::Bool),
        )
    }

    pub(super) fn let_else(
        &mut self,
        pat: &Pat,
        source: &E,
        hint: Option<&Ty>,
        otherwise: &E,
        code: &mut Code,
    ) -> Res<()> {
        if !matches!(otherwise,E::Block(b) if matches!(b.block.stmts.last(),Some(syn::Stmt::Expr(E::Return(_)|E::Break(_)|E::Continue(_),_))))
        {
            return Err("end the let-else block with a return, break or continue".into());
        }
        let (value, root, mode) = self.scrutinee(source, hint)?;
        let value = self.save(value, code);
        let fallback = self.expr(otherwise, None)?;
        let (_, test, mut setup) = self.pattern_test(&value, pat, None, root, mode)?;
        code.extend(test.code);
        setup.extend(Expr::void().code);
        code.push(Step::If(setup, fallback.code));
        code.push(Step::Drop);
        Ok(())
    }

    // Defer the final binding assignments until the success block. This
    // keeps a tested payload in the same symbolic path as its uses.
    pub(super) fn condition(&mut self, e: &E) -> Res<(Expr, Code)> {
        match e {
            E::Let(l) => {
                let mut code = vec![];
                let (value, root, mode) = self.scrutinee(&l.expr, None)?;
                let v = self.save(value, &mut code);
                let (_, test, setup) = self.pattern_test(&v, &l.pat, None, root, mode)?;
                Ok((append(code, test), setup))
            }
            E::Binary(b) if matches!(b.op, syn::BinOp::And(_)) => {
                let (left, before) = self.condition(&b.left)?;
                let (right, after) = self.condition(&b.right)?;
                Ok((then(left, append(before, right)), after))
            }
            _ => Ok((self.expr(e, Some(&Ty::Bool))?, vec![])),
        }
    }

    fn pattern_test(
        &mut self,
        value: &Expr,
        pat: &Pat,
        guard: Option<&E>,
        root: &E,
        mode: views::View,
    ) -> Res<(Vec<Pattern>, Expr, Code)> {
        let outer = self.names.clone();
        let endpoint = self.prng_endpoint(root)?;
        let mut common: Option<Bindings> = None;
        let mut paths = vec![];
        let mut tests = vec![];
        let choices = alternatives(pat)?;
        let alternatives = choices.len() > 1;
        for mut choice in choices {
            let borrowed = if let views::View::Split(locations) = mode {
                self.split_payload(&mut choice, locations, alternatives)?
            } else if let views::View::Disjoint(parts) = mode {
                parts.payload(&choice, alternatives)?
            } else if outcomes::parts(&value.ty).is_some() {
                self.match_view(&mut choice, root, mode, alternatives)?
                    .into_iter()
                    .collect()
            } else {
                vec![]
            };
            self.names.clone_from(&outer);
            let base = self.locals.len() as u32;
            let mut setup = vec![];
            let access = local::Access {
                source: root,
                mode,
                alternatives,
            };
            let (pattern, test) = if let Some(bound) = &endpoint {
                self.bound_arm(value, bound, &choice, &mut setup, base)?
            } else {
                self.view_arm(value, &choice, &mut setup, base, Some(access))?
            };
            for binding in borrowed {
                self.link_payload(binding, base)?;
            }
            paths.push(pattern);
            let local: Bindings = self
                .names
                .iter()
                .filter(|(_, (slot, _))| *slot >= base)
                .map(|(id, &entry)| (id.clone(), entry))
                .collect();
            if let Some(names) = &common {
                if !names.keys().eq(local.keys()) {
                    return Err("all alternatives must bind the same names".into());
                }
                for (name, &(target, mutable)) in names {
                    let (source, other) = local[name];
                    if mutable != other
                        || self.locals[target as usize] != self.locals[source as usize]
                        || (endpoint.is_some()
                            && self.references.get(&target) != self.references.get(&source))
                    {
                        return Err(format!(
                            "different binding types for {name} in alternatives"
                        ));
                    }
                    setup.extend([Step::Get(source), Step::Set(target)]);
                }
            } else {
                common = Some(local);
            }
            tests.push((test, setup));
        }
        self.names = outer;
        let common = common.unwrap();
        self.names.extend(common.clone());
        let guarded = guard.is_some();
        if !guarded && tests.len() == 1 {
            let (test, setup) = tests.pop().unwrap();
            return Ok((paths, test, setup));
        }
        let (guard, after) = match guard {
            Some(test) => {
                // A guard may only inspect a pattern binding. Its arm
                // becomes mutable after the guard is known to have held.
                for name in common.keys() {
                    self.names.get_mut(name).unwrap().1 = false;
                }
                let result = self.condition(test)?;
                for (name, (slot, mutable)) in common {
                    let binding = self.names.get_mut(&name).unwrap();
                    if binding.0 == slot {
                        binding.1 = mutable;
                    }
                }
                result
            }
            None => (flag(true), vec![]),
        };
        if tests.len() > 1 && expr::cost(&guard.code) * tests.len() > 16384 {
            return Err("pattern guard expands to too many instructions".into());
        }
        let mut combined = None;
        for (test, setup) in tests.into_iter().rev() {
            // Rust retries a guard when another alternative matches. The
            // selected arm body is still emitted exactly once.
            let check = if setup.is_empty() && !guarded {
                test
            } else {
                then(test, append(setup, guard.clone()))
            };
            combined = Some(match combined {
                Some(no) => select(check, flag(true), no),
                None => check,
            });
        }
        Ok((paths, combined.unwrap(), after))
    }

    fn arm(
        &mut self,
        value: &Expr,
        pat: &Pat,
        prefix: &mut Code,
        base: u32,
    ) -> Res<(Pattern, Expr)> {
        self.view_arm(value, pat, prefix, base, None)
    }

    // The Soroban union layout is [symbol, payload...]. Only project these
    // members in the arm selected by the symbol, including during conversion.
    pub(super) fn union_fields(&self, value: &Expr, fields: &[Ty]) -> Vec<Expr> {
        fields
            .iter()
            .enumerate()
            .map(|(i, t)| {
                Expr::call(
                    Op::Field((i + 1).to_string()),
                    vec![value.clone()],
                    self.defs.record_member(&value.ty, t),
                )
            })
            .collect()
    }

    pub(super) fn union_case(&self, value: &Expr, case: &str) -> Res<Expr> {
        let tag = Expr::call(Op::Field("0".into()), vec![value.clone()], Ty::Symbol);
        let symbol = Expr::call(Op::Data(case.as_bytes().to_vec()), vec![], Ty::Symbol);
        self.arithmetic("==", tag, symbol)
    }

    fn view_arm(
        &mut self,
        value: &Expr,
        pat: &Pat,
        prefix: &mut Code,
        base: u32,
        access: Option<local::Access<'_>>,
    ) -> Res<(Pattern, Expr)> {
        if let Some(test) = self.enum_arm(value, pat, prefix, base, access)? {
            return Ok(test);
        }
        if let Pat::TupleStruct(p) = pat {
            if value.ty.arithmetic_wrapper().is_some() {
                let inner = word_ops::binding(&value.ty, p)?;
                return self.view_arm(&word_ops::raw(value.clone()), inner, prefix, base, None);
            }
        }
        let count_cases = match &value.ty {
            Ty::Bool
            | Ty::Option(_)
            | Ty::LocalOption(_)
            | Ty::Result(..)
            | Ty::LocalResult(..)
            | Ty::InvokeError
            | Ty::DisjointError
            | Ty::AddressPayload => 2,
            Ty::Ordering => 3,
            Ty::Named(n) | Ty::LocalRecord(n) => match &self.defs.types[n] {
                Data::Enum(c, _) => c.len(),
                Data::Union(c) => c.len(),
                _ => 0,
            },
            _ => 0,
        };
        let (key, args) = match pat {
            Pat::Wild(_) => return Ok((vec![], flag(true))),
            Pat::Paren(p) => return self.view_arm(value, &p.pat, prefix, base, access),
            Pat::Reference(r) if value.ty == Ty::IntErrorKind && r.mutability.is_none() => {
                return self.view_arm(value, &r.pat, prefix, base, access);
            }
            Pat::Range(r) => return self.interval(value, r),
            Pat::Tuple(_) | Pat::Slice(_) | Pat::Struct(_) => {
                return self.product_pattern(value, pat, prefix, base)
            }
            Pat::Path(p) if value.ty.primitive() => {
                return self.scalar_pattern(value, &E::Path(p.clone()))
            }
            Pat::Path(p) => (
                p.path.to_token_stream().to_string().replace(' ', ""),
                vec![],
            ),
            Pat::TupleStruct(p) => {
                let key = p.path.to_token_stream().to_string().replace(' ', "");
                if self.record_pattern(&p.path, &value.ty)? {
                    return self.product_pattern(value, pat, prefix, base);
                }
                (key, p.elems.iter().collect::<Vec<_>>())
            }
            Pat::Ident(p) if p.ident == "None" => ("None".into(), vec![]),
            Pat::Ident(p) => {
                let name = p.ident.to_string();
                if self.defs.constants.contains_key(&name) {
                    let id = &p.ident;
                    return self.scalar_pattern(value, &syn::parse_quote!(#id));
                }
                if p.by_ref.is_some()
                    || self.names.get(&name).is_some_and(|(slot, _)| *slot >= base)
                {
                    return Err(format!("duplicate or unsupported pattern binding {name}"));
                }
                let slot = self.bind(&name, value.ty.clone(), p.mutability.is_some())?;
                prefix.extend(value.code.clone());
                prefix.push(Step::Set(slot));
                if matches!(value.ty, Ty::HeapVec(_)) {
                    self.bind_capacity(slot, self.failed_box_capacity(value), prefix);
                }
                return match &p.subpat {
                    Some((_, sub)) => self.arm(value, sub, prefix, base),
                    None => Ok((vec![], flag(true))),
                };
            }
            Pat::Lit(l) if value.ty.primitive() => {
                return self.scalar_pattern(value, &E::Lit(l.clone()))
            }
            Pat::Lit(l) => {
                let v = self.expr(&E::Lit(l.clone()), Some(&value.ty))?;
                return Ok((
                    vec![Case::Variant(l.to_token_stream().to_string(), count_cases)],
                    self.arithmetic("==", value.clone(), v)?,
                ));
            }
            _ => return Err("expected a variant binding, range, literal or _".into()),
        };
        let key = if outcomes::parts(&value.ty).is_some() {
            outcomes::variant(&key).map_or(key, str::to_owned)
        } else {
            key
        };
        let mut bindings = vec![];
        let mut test = match &value.ty {
            Ty::AddressPayload => {
                let (tag, bytes) = address_payload::variant(&key, value)?;
                bindings.push(bytes);
                tag
            }
            Ty::DisjointError => {
                let e = slices::disjoint::error(&key)
                    .ok_or("expected a GetDisjointMutError variant")?;
                self.arithmetic("==", value.clone(), e)?
            }
            Ty::IntErrorKind => {
                let kind = Self::int_kind(&key).ok_or("expected an IntErrorKind variant")?;
                self.arithmetic("==", value.clone(), kind)?
            }
            Ty::Ordering => {
                let k = order::variant(&key).ok_or("expected an Ordering variant")?;
                self.arithmetic("==", value.clone(), order::value(k))?
            }
            Ty::Option(inner) | Ty::LocalOption(inner)
                if matches!(key.as_str(), "Some" | "None") =>
            {
                let test = outcomes::present(value);
                if key == "Some" {
                    bindings.push(outcomes::get(value, inner));
                    test
                } else {
                    self.arithmetic("==", test, Expr::literal(Ty::Bool, 0))?
                }
            }
            Ty::LocalResult(ok, error) if matches!(key.as_str(), "Ok" | "Err") => {
                let test = fallible::status(value);
                if key == "Ok" {
                    bindings.push(fallible::payload(value, ok));
                    test
                } else {
                    if **error == Ty::OpaqueError && !matches!(args.as_slice(), [syn::Pat::Wild(_)])
                    {
                        return Err("use Err(_) to handle a conversion error".into());
                    }
                    bindings.push(fallible::payload(value, error));
                    self.arithmetic("==", test, Expr::literal(Ty::Bool, 0))?
                }
            }
            Ty::Result(ok, error) if matches!(key.as_str(), "Ok" | "Err") => {
                let test = Expr::call(Op::IsSome, vec![value.clone()], Ty::Bool);
                if key == "Ok" {
                    bindings.push(Expr::call(Op::Unwrap, vec![value.clone()], *ok.clone()));
                    test
                } else {
                    bindings.push(Expr::call(
                        Op::UnwrapError,
                        vec![value.clone()],
                        *error.clone(),
                    ));
                    self.arithmetic("==", test, Expr::literal(Ty::Bool, 0))?
                }
            }
            Ty::InvokeError
                if matches!(key.as_str(), "InvokeError::Abort" | "InvokeError::Contract") =>
            {
                let test = Expr::call(Op::IsContractError, vec![value.clone()], Ty::Bool);
                if key == "InvokeError::Contract" {
                    bindings.push(Expr::call(Op::ErrorCode, vec![value.clone()], Ty::U32));
                    test
                } else {
                    self.arithmetic("==", test, Expr::literal(Ty::Bool, 0))?
                }
            }
            Ty::Named(id) | Ty::LocalRecord(id) if key.starts_with(&format!("{id}::")) => {
                if let Data::Union(variants) = &self.defs.types[id] {
                    let case = key.split_once("::").unwrap().1;
                    let fields = variants.get(case).ok_or("unknown union case")?;
                    bindings = self.union_fields(value, fields);
                    self.union_case(value, case)?
                } else {
                    let expected = self.local(&key, None)?;
                    self.arithmetic("==", value.clone(), expected)?
                }
            }
            _ => return Err("pattern does not match the value type".into()),
        };
        count(&key, args.len(), bindings.len())?;
        let mut path = vec![Case::Variant(key, count_cases)];
        let mut constrained = false;
        for (arg, binding) in args.iter().zip(bindings) {
            let (nested, check) = self.arm(&binding, arg, prefix, base)?;
            if !nested.is_empty() {
                test = then(test, check);
                if args.len() == 1 {
                    path.extend(nested);
                } else {
                    constrained = true;
                }
            }
        }
        if constrained {
            path.push(Case::Partial(pat.to_token_stream().to_string()));
        }
        Ok((path, test))
    }

    fn arm_value(&mut self, e: &E, known: Option<&Ty>, default: &Ty, fixed: bool) -> Res<Expr> {
        // The SDK byte argument ABI admits u8 in a U32Val lane. An
        // explicit integer suffix in a Rust match fixes the actual type.
        if let Some(ty) = known.filter(|t| fixed && t.primitive()) {
            let v = self.expr(e, None)?;
            if v.ty != *ty {
                return Err(format!("expected {ty:?}, got {:?}", v.ty));
            }
            return Ok(v);
        }
        if known.is_none() && *default == Ty::I32 {
            // A target-only call (e.g. Default::default()) can still use
            // the integer default. Let calls with operands or explicit type
            // arguments infer their own output before checking the branch.
            let contextual = match e {
                E::Call(c) if c.args.is_empty() => matches!(&*c.func, E::Path(p)
                    if p.path.segments.iter().all(|s| s.arguments.is_none())),
                E::MethodCall(m) => m.args.is_empty() && m.turbofish.is_none(),
                _ => false,
            };
            if contextual {
                return self.expression(e, Some(default));
            }
        }
        self.expr(e, known)
    }

    pub(super) fn pattern(&mut self, m: &syn::ExprMatch, hint: Option<&Ty>) -> Res<Expr> {
        let (value, root, mode) = self.scrutinee(&m.expr, None)?;
        let mut code = vec![];
        let arg = self.save(value, &mut code);
        let mut seen: Vec<Pattern> = vec![];
        let mut parts = vec![];
        let mut fallback = None;
        let mut ty = hint.cloned();
        let infer = hint.is_none() && !self.defs.contracts.is_empty();
        let mut default = Ty::Void;
        let exits = |v: &Expr| matches!(v.code.last(), Some(Step::Return | Step::Leave(_)));
        for arm in &m.arms {
            if fallback.is_some() {
                return Err("expected a final fallback".into());
            }
            let names = self.names.clone();
            let loaned = self.loaned.clone();
            let integer = infer && arm_integer(&arm.body);
            let flexible = integer && inference::flexible(&arm.body);
            let fixed = integer && !flexible;
            if matches!(arm.pat, Pat::Wild(_)) && arm.guard.is_none() {
                fallback = Some(self.arm_value(&arm.body, ty.as_ref(), &default, fixed)?);
            } else {
                let (paths, test, setup) = self.pattern_test(
                    &arg,
                    &arm.pat,
                    arm.guard.as_ref().map(|(_, v)| &**v),
                    root,
                    mode,
                )?;
                if paths
                    .iter()
                    .any(|path| seen.iter().any(|previous| path.starts_with(previous)))
                {
                    return Err("duplicate match arm".into());
                }
                if arm.guard.is_none() {
                    seen.extend(paths);
                }
                // An SDK integer literal defaults to i32 only if no
                // other returning arm supplies a concrete integer type.
                // Keep guards and all nonliteral bodies in source order.
                let body = if ty.is_none() && flexible {
                    default = Ty::I32;
                    ArmBody::Integer(setup, &arm.body)
                } else if ty.is_none() && self.bare_none(&arm.body) {
                    ArmBody::Missing(setup)
                } else {
                    let body = self.arm_value(&arm.body, ty.as_ref(), &default, fixed)?;
                    if !exits(&body) {
                        ty = Some(body.ty.clone());
                    }
                    ArmBody::Ready(append(setup, body))
                };
                parts.push((test, body));
            }
            self.names = names;
            self.loaned = loaned;
        }
        // The ordinary lowering still owns exhaustiveness, arm inference,
        // coercions and all binding setup. Only a match made entirely of
        // unguarded single alternatives may share its outer decision.
        let share = !self.spec
            && matches!(mode, views::View::Owned)
            && fallback.is_none()
            && m.arms.iter().all(|arm| arm.guard.is_none())
            && seen.len() == parts.len();
        let mut result = if let Some(mut fallback) = fallback {
            if ty.is_none() && exits(&fallback) {
                fallback.ty = default;
            }
            fallback
        } else {
            if !exhaustive(&seen.iter().map(Vec::as_slice).collect::<Vec<_>>()) {
                return Err("non-exhaustive match".into());
            }
            Expr::call(Op::Assert, vec![flag(false)], ty.unwrap_or(default))
        };
        for (test, body) in parts.into_iter().rev() {
            let mut yes = match body {
                ArmBody::Ready(value) => value,
                ArmBody::Missing(setup) => {
                    append(setup, outcomes::inferred_none(Some(&result.ty))?)
                }
                ArmBody::Integer(setup, e) => {
                    // Reuse ordinary literal lowering, including overflow
                    // diagnostics. SDK wrappers are not Rust integer types.
                    let hint = result.ty.primitive().then_some(&result.ty);
                    append(setup, self.expr(e, hint)?)
                }
            };
            if exits(&yes) {
                yes.ty = result.ty.clone();
            }
            result = branch(test, yes, result)?;
        }
        if share {
            if let Some(shared) = dispatch::root(&arg, m.arms.len(), &result) {
                result.code = shared;
            }
        }
        Ok(append(code, result))
    }
}
