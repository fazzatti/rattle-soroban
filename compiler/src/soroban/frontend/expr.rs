use super::*;
use quote::ToTokens;

pub(super) fn bare(e: &E) -> bool {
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

pub(super) fn cost(code: &Code) -> usize {
    code.iter()
        .map(|s| match s {
            Step::If(a, b) | Step::While(a, b) => 1 + cost(a) + cost(b),
            Step::Block(body) => 1 + cost(body),
            Step::Bounded(test, body, n) => (cost(test) + cost(body) + 4) * (*n as usize + 1),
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
    let expanded = (cost(&test) + cost(&body) + 4) * (limit as usize + 1);
    if expanded > 16_384 {
        return Err("bounded loop expands to too many instructions".into());
    }
    // Keep a compact counter when the projected expansion exceeds
    // a small guard and body. On the paired contracts even two passes
    // over a nontrivial body cost more to install than this template.
    // Preserve the size check above for proof expansion in either case.
    if limit >= 2 && expanded >= 36 {
        Ok(vec![Step::Bounded(test, body, limit)])
    } else {
        Ok(unroll(&test, &body, limit))
    }
}

// Byte and text cursors have a static execution bound when the
// input is short. Longer or dynamically sized inputs retain a loop.
pub(super) fn bounded_scan(test: Code, body: Code, capacity: u32) -> Res<Code> {
    bounded(test, body, (capacity <= 64).then_some(capacity))
}

fn literal(l: &syn::Lit, negative: bool, hint: Option<&Ty>, sdk: bool) -> Res<Expr> {
    match l {
        syn::Lit::Int(n) => {
            let ty = if !n.suffix().is_empty() {
                match n.suffix() {
                    "usize" => Ty::U32,
                    "isize" => Ty::I32,
                    suffix => Ty::simple(suffix).ok_or("unknown integer suffix")?,
                }
            } else {
                hint.filter(|t| t.integer().is_some())
                    .cloned()
                    .unwrap_or(if sdk || negative { Ty::I32 } else { Ty::U32 })
            };
            let s = format!("{}{}", if negative { "-" } else { "" }, n.base10_digits());
            Ok(Expr::literal(ty.clone(), number(&ty, &s)?))
        }
        syn::Lit::Char(c) if !negative => Ok(chars::literal(c.value())),
        syn::Lit::Byte(n) if !negative => Ok(Expr::literal(Ty::U8, n.value())),
        syn::Lit::Bool(b) if !negative => Ok(Expr::literal(Ty::Bool, u8::from(b.value()))),
        syn::Lit::Str(s) if !negative => {
            if matches!(hint, None | Some(Ty::Text(_))) {
                return Ok(text::literal(&s.value()));
            }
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
    Ok(select(test.expect(&Ty::Bool)?, yes, no))
}

// Compiler-built cases already have a boolean condition and identical arm
// types. Source branches must go through branch() for coercions and errors.
pub(super) fn select(test: Expr, yes: Expr, no: Expr) -> Expr {
    debug_assert_eq!(test.ty, Ty::Bool);
    debug_assert_eq!(yes.ty, no.ty);
    let mut code = test.code;
    code.push(Step::If(yes.code, no.code));
    Expr { ty: yes.ty, code }
}

pub(super) fn boolean_integer(v: Expr, ty: Ty) -> Res<Expr> {
    branch(v, Expr::literal(ty.clone(), 1), Expr::literal(ty, 0))
}

impl Scope<'_> {
    // Evaluate once, even when a test and a subsequent extraction both
    // need the result of a host call or a stateful helper.
    pub(super) fn save(&mut self, value: Expr, code: &mut Code) -> Expr {
        let slot = self.locals.len() as u32;
        let capacity = self.failed_box_capacity(&value);
        if let Some(depths) = self.tuple_depths(&value) {
            self.tuple_refs.insert(slot, depths.to_vec());
        }
        self.locals.push(value.ty.clone());
        code.extend(value.code);
        code.push(Step::Set(slot));
        self.bind_capacity(slot, capacity, code);
        Expr::one(value.ty, Step::Get(slot))
    }

    fn propagate(&mut self, operand: &E, hint: Option<&Ty>, pointer: bool) -> Res<Expr> {
        if let Some(ok) = hint.filter(|t| t.primitive() || matches!(t, Ty::Bool | Ty::Char)) {
            let context = if matches!(operand, E::MethodCall(m) if m.method == "ok") {
                ok.clone().optional()
            } else {
                Ty::LocalResult(Box::new(ok.clone()), Box::new(Ty::OpaqueError))
            };
            if let Some(v) = self.primitive_conversion(operand, Some(&context), pointer)? {
                return self.propagate_value(v);
            }
        }
        let expected = match operand {
            E::MethodCall(m) if m.method == "parse" => hint.and_then(Ty::parse_result),
            E::MethodCall(m)
                if m.method == "ok"
                    && matches!(&*m.receiver, E::MethodCall(p) if p.method == "parse") =>
            {
                hint.cloned().map(Ty::optional)
            }
            _ => None,
        };
        let input = self.expr(operand, expected.as_ref())?;
        self.propagate_value(input)
    }

    pub(super) fn propagate_value(&mut self, input: Expr) -> Res<Expr> {
        let mut code = vec![];
        let value = self.save(input, &mut code);
        let (ret, step) = self.destination();
        let ret = ret.unwrap_or_else(|| {
            self.infer_destination(value.ty.clone());
            value.ty.clone()
        });
        // core::num::TryFromIntError implements From<Infallible>. The
        // success arm is the only inhabited one in that conversion.
        use types::ConversionKind::{Infallible, TryFromIntError};
        if let (Ty::LocalResult(ok, err), Ty::LocalResult(_, target)) = (&value.ty, &ret) {
            if **err == Ty::ConversionError(Infallible)
                && **target == Ty::ConversionError(TryFromIntError)
            {
                code.extend(Expr::call(Op::Assert, vec![outcomes::present(&value)], Ty::Void).code);
                code.push(Step::Drop);
                return Ok(pattern::append(code, outcomes::get(&value, ok)));
            }
        }
        let (inner, failure) = match (outcomes::parts(&value.ty), outcomes::parts(&ret)) {
            (Some((inner, err)), Some((_, target))) if err == target => {
                (inner, err.map(|e| outcomes::error(&value, e)))
            }
            (Some((inner, Some(err))), Some((_, Some(Ty::Error)))) if err.sdk_conversion_error(self.defs) => {
                (inner, Some(self.associated_error(&value, err)?))
            }
            _ => return Err("? needs an Option return or a Result with the same error type or an SDK error convertible to Error".into()),
        };
        let failure = outcomes::absent(failure, &ret);
        let mut stop = failure.code;
        stop.push(step);
        code.extend(outcomes::present(&value).code);
        code.push(Step::If(Expr::void().code, stop));
        code.push(Step::Drop);
        Ok(pattern::append(code, outcomes::get(&value, inner)))
    }

    pub(super) fn arithmetic(&self, op: &str, left: Expr, right: Expr) -> Res<Expr> {
        if left.ty.arithmetic_wrapper().is_some()
            && matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=" | "min" | "max")
        {
            return self.wrapper_compare(op, left, right);
        }
        if matches!(left.ty, Ty::NonZero(_)) || matches!(right.ty, Ty::NonZero(_)) {
            return self.nonzero_binary(op, left, right);
        }
        let ty = left.ty.clone();
        if let Ty::Curve(kind) = ty {
            if matches!(op, "+" | "-" | "*") {
                return curves::ops::binary(kind, op, left, right);
            }
        }
        let shift = matches!(op, "<<" | ">>");
        let right = right.expect(if shift { &Ty::U32 } else { &ty })?;
        // On the ordered pair false < true, eager AND and OR are
        // min and max. Both operands remain on the ordinary call path,
        // even if the first already determines the returned bit.
        let op = match (op, &ty) {
            ("&", Ty::Bool) => "min",
            ("|", Ty::Bool) => "max",
            ("^", Ty::Bool) => "!=",
            _ => op,
        };
        let ret = match op {
            "==" | "!=" => Ty::Bool,
            "<" | ">" | "<=" | ">=" if order::comparable(&ty).is_ok() => Ty::Bool,
            "min" | "max" if order::comparable(&ty).is_ok() => ty,
            "rem_euclid" | "+" | "-" | "*" | "/" | "%" | "<<" | ">>" | "&" | "|" | "^"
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
        if let Some(v) = self.pointer_comparison(e, &op)? {
            return Ok(v);
        }
        let shift = matches!(op.as_str(), "<<" | ">>");
        let hint = hint.filter(|t| t.integer().is_some() || t.arithmetic_wrapper().is_some());
        let (left, right) = if (bare(&e.left) || word_ops::bare(&e.left) || self.undecided(&e.left))
            && !bare(&e.right)
            && !shift
        {
            let right = match hint {
                Some(t) => self.divisor_operand(&e.right, t, &op)?,
                None => self.expr(&e.right, None)?,
            };
            (self.divisor_operand(&e.left, &right.ty, &op)?, right)
        } else {
            let left = self.expr(&e.left, hint)?;
            if left.ty == Ty::OwnedText && op == "+" {
                let rhs = self.string_rhs(&e.right)?;
                self.consume_text(&e.left)?;
                return Ok(owned_text::join(left, rhs));
            }
            if matches!(left.ty, Ty::Text(_)) || left.ty.string_storage() {
                let right = owned_text::view(self.expr(&e.right, None)?);
                return self.compare_text(&op, owned_text::view(left), right);
            }
            let expected = match left.ty {
                Ty::Curve(kind) => curves::ops::rhs(kind, &op),
                _ if shift => Ty::U32,
                _ => left.ty.clone(),
            };
            let right = self.divisor_operand(&e.right, &expected, &op)?;
            (left, right)
        };
        if left.ty == Ty::SolUint256 {
            return self.sol_math(&op, left, right);
        }
        if left.ty.arithmetic_wrapper().is_some() {
            return self.wrapper_op(&op, left, right);
        }
        self.arithmetic(&op, left, right)
    }

    fn structure(&mut self, e: &syn::ExprStruct) -> Res<Expr> {
        let key = e
            .path
            .get_ident()
            .ok_or("expected a struct name")?
            .to_string();
        let key = match self.defs.names.aliases.get(&key) {
            Some(t) => self
                .defs
                .names
                .parse(t)?
                .data_name()
                .map(str::to_owned)
                .unwrap_or(key),
            None => key,
        };
        if let Some(fields) = self.defs.names.solidity.get(&key) {
            return self.sol_record(key, fields, e);
        }
        let ty = self.defs.names.record(&key).local(self.defs);
        let Some((fields, true)) = self.defs.record_fields(&ty) else {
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
            let base = self.expr(rest, Some(&ty))?;
            if !matches!(base.code.as_slice(), [Step::Get(_)]) {
                return Err("bind the struct update base to a local first".into());
            }
            for (id, t) in fields.iter() {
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
        Ok(Expr::call(Op::Pack(names), values, ty))
    }

    fn field(&mut self, e: &syn::ExprField, hint: Option<&Ty>) -> Res<Expr> {
        if let Some(value) = self.event_field(e)? {
            return Ok(value);
        }
        if let Some(address) = self.client_address(e)? {
            return Ok(address);
        }
        if let Some((_, item)) = self.selection_field(e)? {
            return Ok(item);
        }
        let inferred = self.field_word(&e.base, hint);
        let v = self.expr(&e.base, inferred.as_ref())?;
        self.project(v, e.member.to_token_stream().to_string())
    }

    // A missing value without type parameters can use a later arm.
    // Defer only the constructor. A binding or constant with the same
    // spelling must keep its original scope and evaluation order.
    pub(super) fn bare_none(&self, e: &E) -> bool {
        let e = borrows::strip(e);
        if let E::Block(b) = e {
            return b.label.is_none()
                && matches!(b.block.stmts.as_slice(), [syn::Stmt::Expr(t, None)] if self.bare_none(t));
        }
        path(e).is_ok_and(|name| {
            let shadowed = (name == "Option::None" && self.defs.types.contains_key("Option"))
                || self.names.contains_key(&name)
                || self.literals.contains_key(&name)
                || self.defs.constants.contains_key(&name);
            !shadowed && outcomes::variant(&name) == Some("None")
        })
    }

    pub(super) fn expression(&mut self, e: &E, hint: Option<&Ty>) -> Res<Expr> {
        self.expression_with_pointer(e, hint, false)
    }

    pub(super) fn expression_with_pointer(
        &mut self,
        e: &E,
        hint: Option<&Ty>,
        pointer: bool,
    ) -> Res<Expr> {
        if let Some(v) = self.enum_constructor(e, hint)? {
            return Ok(v);
        }
        if let Some(value) = self.xdr_query(e)? {
            return Ok(value);
        }
        match e {
            E::Path(_) => {
                if let Some(v) = self.nonzero_path(e, None, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.wrapper_path(e, None, hint)? {
                    return Ok(v);
                }
                match self.typed_variant(e, None, hint)? {
                    Some(v) => Ok(v),
                    None => self.local(&path(e)?, hint),
                }
            }
            E::Paren(p) => self.expr(&p.expr, hint),
            E::Reference(r) if r.mutability.is_none() => self.expr(&r.expr, hint),
            E::Lit(v) => literal(&v.lit, false, hint, !self.defs.contracts.is_empty()),
            E::Repeat(r) => self.rust_array(arrays::Literal::Repeat(r), hint),
            E::Array(a) => self.rust_array(arrays::Literal::List(a), hint),
            E::Unary(u) => match u.op {
                syn::UnOp::Neg(_) => {
                    if let E::Lit(l) = &*u.expr {
                        return literal(&l.lit, true, hint, !self.defs.contracts.is_empty());
                    }
                    let v = self.expr(&u.expr, hint)?;
                    if let Ty::Curve(kind) = v.ty {
                        return curves::ops::negative(kind, v);
                    }
                    if matches!(v.ty, Ty::NonZero(_)) {
                        return self.nonzero_method(v, "neg", vec![], hint);
                    }
                    if v.ty.arithmetic_wrapper().is_some() {
                        return self.wrapper_neg(v);
                    }
                    self.arithmetic("-", Expr::literal(v.ty.clone(), 0), v)
                }
                syn::UnOp::Not(_) => {
                    let v = self.expression(&u.expr, hint)?;
                    if v.ty.primitive() || v.ty.arithmetic_wrapper().is_some() {
                        let t = v.ty.clone();
                        let v = if t.primitive() { v } else { word_ops::raw(v) };
                        let ones = if v.ty.integer().unwrap().1 {
                            "-1".into()
                        } else {
                            v.ty.bounds().1
                        };
                        let mask = Expr::literal(v.ty.clone(), ones);
                        let inverted = self.arithmetic("^", v, mask)?;
                        return Ok(if t.primitive() {
                            inverted
                        } else {
                            inverted.array_view(t)
                        });
                    }
                    self.arithmetic("==", v, Expr::literal(Ty::Bool, 0))
                }
                syn::UnOp::Deref(_) if self.reference_depth(&u.expr) > 0 => {
                    self.expr(&u.expr, hint)
                }
                syn::UnOp::Deref(_) if matches!(&*u.expr, E::MethodCall(m) if m.method == "as_val" || m.method == "as_bytes" || m.method == "as_u256") => {
                    self.expr(&u.expr, hint)
                }
                syn::UnOp::Deref(_) if self.handle(&u.expr).is_none() => {
                    if let E::Lit(syn::ExprLit {
                        lit: syn::Lit::ByteStr(data),
                        ..
                    }) = borrows::strip(&u.expr)
                    {
                        // Dereferencing a byte literal copies its [u8; N].
                        let width = data.value().len() as u32;
                        let bytes = self.expr(&u.expr, None)?;
                        return Ok(bytes.array_view(Ty::Array(Box::new(Ty::U8), width)));
                    }
                    self.boxed_deref(&u.expr, hint)
                }
                _ => Err("unsupported unary operator".into()),
            },
            E::Binary(b) => self.binary(b, hint),
            E::Cast(c) => {
                if let Some(value) = self.erase_box(&c.expr, &c.ty)? {
                    return Ok(value);
                }
                let ty = self.local_type(&c.ty)?;
                ty.valid(self.defs)?;
                let v = if let Some((_, tag)) = xdr::variant_tag(&c.expr)? {
                    Expr::literal(Ty::I32, tag)
                } else {
                    self.expr(&c.expr, None)?
                };
                if v.ty == Ty::Val {
                    ty.require_abi_width()?;
                }
                if ty == Ty::Val {
                    return v.expect(&ty);
                }
                if ty == Ty::Char && v.ty == Ty::U8 {
                    return Ok(v.array_view(Ty::Char));
                }
                let v = if (v.ty == Ty::Char || self.scalar_enum(&v.ty)) && ty.primitive() {
                    v.array_view(Ty::U32)
                } else {
                    v
                };
                if v.ty == Ty::Bool && ty.primitive() {
                    return boolean_integer(v, ty);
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
            E::Tuple(t) if t.elems.len() <= 13 => {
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
            E::Struct(s) => match self.generic_literal(s, hint)? {
                Some(v) => Ok(v),
                None => self.structure(s),
            },
            E::Field(f) => match self.range_field(f)? {
                Some(v) => Ok(v),
                None => self.field(f, hint),
            },
            E::Block(b) => self.block_with_pointer(&b.block, hint, pointer),
            E::Call(c) => {
                if let Some(v) = self.associated_service_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.associated_value_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.associated_client_call(c)? {
                    return Ok(v);
                }
                if let Some(v) = self.nonzero_path(&c.func, Some(&c.args), hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.primitive_conversion(e, hint, pointer)? {
                    return Ok(v);
                }
                if let Some(v) = self.sdk_trait_conversion(e, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.parse_function(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.outcome_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.wrapper_path(&c.func, Some(&c.args), hint)? {
                    return Ok(v);
                }
                if let Some(target) = self.trait_target(&c.func, || {
                    c.args.first().and_then(|e| self.trait_receiver(e))
                })? {
                    let mut call = c.clone();
                    *call.func = target;
                    return self.expr(&E::Call(call), hint);
                }
                if let Some(v) = self.boxed_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.record_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.tree_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.heap_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.owned_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.closure_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.typed_variant(&c.func, Some(&c.args), hint)? {
                    return Ok(v);
                }
                if !self.defs.templates.is_empty() {
                    let args = c
                        .args
                        .iter()
                        .map(specialize::Input::Source)
                        .collect::<Vec<_>>();
                    if let Some(v) = self.specialized(&c.func, &args, hint)? {
                        return Ok(v);
                    }
                }
                if let Some(v) = self.random_trait(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.sdk_vec_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.conversion_call(c, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.event_call(c)? {
                    return Ok(v);
                }
                let name = path(&c.func)?;
                self.call(&name, c.args.iter().collect(), hint)
            }
            E::MethodCall(m) => {
                if let Some(v) = self.explicit_parse(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.range_contains(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.range_query(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.nonzero_conversion(m, hint)? {
                    return Ok(v);
                }
                if (m.method == "encode_utf8" || m.method == "encode_utf16") && !m.args.is_empty() {
                    return self.encode_scalar(m).map(|(_, v)| v);
                }
                if let Some((_, v)) = self.scratch_write(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.pin_method(m, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.any_box_method(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.box_conversion_method(m, hint)? {
                    return Ok(v);
                }
                if self.box_view(m).is_some() {
                    return self.boxed_borrow(m);
                }
                if let Some(v) = self.pointer_method(m)? {
                    return Ok(v);
                }
                if !self.defs.inherent.is_empty() {
                    if let Some(v) = self.receiver_call(m, hint)? {
                        return Ok(v);
                    }
                }
                if let Some(v) = self.primitive_conversion(e, hint, pointer)? {
                    return Ok(v);
                }
                if let Some(v) = self.sdk_trait_conversion(e, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.extracted_sdk_conversion(m, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.entry_method(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.tree_relation(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.heap_terminal(m, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.escaped_byte(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.iterator_terminal(m, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.slice_projection(m)? {
                    return Ok(v);
                }
                if let Some(v) = self.viewing_method(m, hint)? {
                    return Ok(v);
                }
                if let Some(v) = self.sdk_method(m, hint)? {
                    return Ok(v);
                }
                let args = m.args.iter().collect::<Args>();
                let id = m.method.to_string();
                if let Ok(key) = path(&m.receiver) {
                    if self.slot_info(&key).is_some() {
                        return self.slot(&key, &id, args);
                    }
                }
                let inferred;
                let operand = match id.as_str() {
                    "min" | "max" if bare(&m.receiver) => hint.filter(|t| t.integer().is_some()),
                    "ok" if matches!(&*m.receiver, E::MethodCall(p) if p.method == "parse" && p.turbofish.is_none()) =>
                    {
                        inferred = hint
                            .and_then(outcomes::parts)
                            .and_then(|(t, _)| t.parse_result());
                        inferred.as_ref()
                    }
                    "unwrap" | "expect" | "unwrap_or" | "unwrap_or_default" if matches!(&*m.receiver, E::MethodCall(p) if p.method == "parse" && p.turbofish.is_none()) =>
                    {
                        inferred = hint.and_then(Ty::parse_result);
                        inferred.as_ref()
                    }
                    "unwrap" | "expect"
                        if matches!(hint, Some(Ty::NonZero(_)))
                            && matches!(&*m.receiver,E::Call(c) if path(&c.func).as_deref()==Ok("NonZero::new")) =>
                    {
                        inferred = hint.cloned().map(Ty::optional);
                        inferred.as_ref()
                    }
                    _ => {
                        inferred = self.word_receiver(m, &id, hint);
                        inferred.as_ref()
                    }
                };
                let receiver = self.expr(&m.receiver, operand)?;
                if matches!(receiver.ty, Ty::Array(..) | Ty::Slice(..) | Ty::HeapVec(_))
                    && matches!(
                        id.as_str(),
                        "join" | "connect" | "repeat" | "to_ascii_lowercase" | "to_ascii_uppercase"
                    )
                {
                    return self.allocated_slice(receiver, m);
                }
                if (matches!(receiver.ty, Ty::Text(_)) || receiver.ty.string_storage())
                    && matches!(
                        id.as_str(),
                        "to_ascii_lowercase"
                            | "to_ascii_uppercase"
                            | "to_lowercase"
                            | "to_uppercase"
                    )
                {
                    return self.text_case_copy(receiver, m);
                }
                if !m.attrs.is_empty()
                    && matches!(id.as_str(), "replace" | "replacen")
                    && (matches!(receiver.ty, Ty::Text(_)) || receiver.ty.string_storage())
                {
                    return self.allocate_text(receiver, &id, args, loop_bound(&m.attrs)?);
                }
                if id == "into" && hint == Some(&Ty::OwnedText) {
                    count(&id, args.len(), 0)?;
                    return self.convert_string(&m.receiver, receiver);
                }
                if let Some(info) = self.value_method(&id, &receiver) {
                    return self.temporary_receiver(m, info, receiver, hint);
                }
                if matches!(
                    (&receiver.ty, id.as_str()),
                    (Ty::OwnedText, "into_bytes" | "into_boxed_str")
                        | (Ty::BoxedText, "into_string")
                        | (Ty::CowText, "into_owned")
                        | (Ty::FromUtf8Error, "into_bytes")
                ) {
                    self.consume_text(&m.receiver)?;
                }
                if (!self.defs.contracts.is_empty()
                    || matches!(
                        receiver.ty,
                        Ty::HeapVec(_)
                            | Ty::HeapDeque(_)
                            | Ty::HeapList(_)
                            | Ty::BinaryHeap(_)
                            | Ty::OwnedText
                    ))
                    && !self.spec
                    && mutation::updates(&receiver.ty, &id)
                {
                    return self.temporary_update(m, receiver, &id);
                }
                // A shared &E can itself be cloned even when E cannot.
                if id == "clone"
                    && args.is_empty()
                    && !generic::marker_allows(&receiver.ty, "Clone")
                    && self.reference_depth(&m.receiver) == 0
                {
                    return Err(format!("{:?} does not implement Clone", receiver.ty));
                }
                self.method(receiver, &id, args, hint)
            }
            E::Index(ix) => {
                if let Some(domain) = self.domain(ix) {
                    let ty = match hint {
                        Some(Ty::Option(t) | Ty::LocalOption(t)) => Some(&**t),
                        _ => None,
                    };
                    return self.read_storage(domain, &ix.index, ty, None);
                }
                if self.spec {
                    if let Ok(key) = path(&ix.expr) {
                        if self.slot_info(&key).is_some() {
                            return self.slot(&key, "read", vec![&ix.index]);
                        }
                    }
                }
                // In Rust a byte string is a borrowed array. Its range
                // selects a local slice, even without a let binding.
                let bytes = self
                    .byte_string_width(borrows::strip(&ix.expr))
                    .filter(|_| matches!(&*ix.index, E::Range(_)))
                    .map(|n| Ty::Array(Box::new(Ty::U8), n));
                let v = boxed::peel(self.expr(&ix.expr, bytes.as_ref())?);
                if matches!(v.ty, Ty::HeapMap(..)) {
                    return self.tree_index(v, &ix.index);
                }
                self.method(v, "get_unchecked", vec![&ix.index], hint)
            }
            E::If(stmt) => {
                let outer = self.names.clone();
                let loans = self.loaned.clone();
                let (test, setup) = self.condition(&stmt.cond)?;
                if hint.is_none() {
                    if let ([syn::Stmt::Expr(first, None)], Some((_, second))) =
                        (stmt.then_branch.stmts.as_slice(), &stmt.else_branch)
                    {
                        if let (E::Tuple(a), E::Block(block)) = (first, &**second) {
                            if let [syn::Stmt::Expr(E::Tuple(b), None)] =
                                block.block.stmts.as_slice()
                            {
                                if a.elems.len() == b.elems.len()
                                    && !a.elems.is_empty()
                                    && a.elems.len() <= 13
                                    && a.elems.iter().any(bare)
                                {
                                    // The unconstrained components of each tuple may
                                    // occupy different positions. Use only outer
                                    // bindings as hints from the opposite branch.
                                    let mut items = vec![];
                                    for (x, y) in a.elems.iter().zip(&b.elems) {
                                        let t = path(y)
                                            .ok()
                                            .and_then(|s| outer.get(&s))
                                            .map(|(i, _)| self.locals[*i as usize].clone())
                                            .filter(|_| bare(x));
                                        items.push(self.expr(x, t.as_ref())?);
                                    }
                                    let ty =
                                        Ty::Tuple(items.iter().map(|e| e.ty.clone()).collect());
                                    let yes = Expr::call(Op::Pack(vec![]), items, ty);
                                    self.names = outer;
                                    self.loaned = loans;
                                    let no = self.expr(second, Some(&yes.ty))?;
                                    return branch(test, pattern::append(setup, yes), no);
                                }
                            }
                        }
                        if bare(first) || self.bare_none(first) {
                            self.names = outer;
                            self.loaned = loans;
                            let no = self.expr(second, None)?;
                            let yes = self.expr(first, Some(&no.ty))?;
                            return branch(test, pattern::append(setup, yes), no);
                        }
                    }
                }
                let yes = self.block(&stmt.then_branch, hint)?;
                self.names = outer;
                self.loaned = loans;
                let no = match &stmt.else_branch {
                    Some((_, e)) => self.expr(e, Some(&yes.ty))?,
                    None => Expr::void(),
                };
                branch(test, pattern::append(setup, yes), no)
            }
            E::Match(m) => self.pattern(m, hint),
            E::Assign(a) => self.assign(&a.left, &a.right, None),
            E::While(w) if !self.spec => {
                self.control
                    .push(control::Target::stop(w.label.as_ref(), Some(&Ty::Void)));
                let outer = self.names.clone();
                let loans = self.loaned.clone();
                let (test, mut setup) = self.condition(&w.cond)?;
                self.control.pop();
                let (body, _) = self.loop_body(w.label.as_ref(), &w.body, Some(&Ty::Void))?;
                self.names = outer;
                self.loaned = loans;
                setup.extend(body);
                Ok(Expr {
                    ty: Ty::Void,
                    code: control::scoped(bounded(
                        test.code,
                        control::scoped(setup),
                        loop_bound(&w.attrs)?,
                    )?),
                })
            }
            E::Loop(l) if !self.spec => {
                let (body, ty) = self.loop_body(l.label.as_ref(), &l.body, hint)?;
                let test = Expr::literal(Ty::Bool, 1);
                let code = bounded(test.code, control::scoped(body), loop_bound(&l.attrs)?)?;
                Ok(Expr {
                    ty,
                    code: control::scoped(code),
                })
            }
            E::Break(b) if !self.spec => {
                self.jump(b.label.as_ref(), b.expr.as_deref(), false, hint)
            }
            E::Continue(c) if !self.spec => self.jump(c.label.as_ref(), None, true, hint),
            E::ForLoop(f) => self.for_loop(f),
            E::Try(t) if !self.spec => match self.guard_access(e)? {
                Some((_, value)) => Ok(value),
                None => self.propagate(&t.expr, hint, pointer),
            },
            E::Return(r) if !self.spec => {
                if !r.attrs.is_empty() {
                    return Err("place the bound on the returned iterator or loop, before the return statement".into());
                }
                self.return_value(r.expr.as_deref(), hint)
            }
            E::Macro(m) => self.mac(&m.mac, hint),
            _ => Err("unsupported expression in Soroban contract".into()),
        }
    }

    /// Resolve a collection element without evaluating the collection again.
    /// Map entries use the host's key order and share a single index.
    pub(super) fn item(&self, container: Expr, index: Expr) -> Res<Expr> {
        let read = |name: &str, ty: &Ty| {
            Expr::call(
                Op::Host(name.into()),
                vec![container.clone(), index.clone()],
                ty.clone(),
            )
        };
        match &container.ty {
            Ty::Array(..)
            | Ty::Slice(..)
            | Ty::HeapVec(_)
            | Ty::HeapDeque(_)
            | Ty::HeapList(_)
            | Ty::BinaryHeap(_) => Ok(arrays::item(container, index)),
            Ty::Vec(t) => Ok(read("vec_get", t)),
            Ty::Bytes | Ty::BytesN(_) => Ok(self.byte_item(read("bytes_get", &Ty::U32))),
            Ty::Map(key, value) => Ok(Expr::call(
                Op::Pack(vec![]),
                vec![read("map_key_by_pos", key), read("map_val_by_pos", value)],
                Ty::Tuple(vec![*key.clone(), *value.clone()]),
            )),
            _ => Err("iteration requires a vector, map or bytes".into()),
        }
    }
}
