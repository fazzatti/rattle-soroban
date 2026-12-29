//! SDK conversion traits. A failed TryFromVal is a local result. FromVal
//! unwraps that same conversion. Bad XDR traps in the host before conversion.
use super::*;
use calls::host_expr;
use stellar_xdr::{ScErrorCode, ScErrorType};

mod borrowed;
mod composite;
mod constructors;
mod contract_error;
pub(super) mod projections;
mod qualified;
mod references;
mod traits;
mod tuple;
mod unwrap;
mod user;
mod xdr;

pub(super) const CONVERSION_ERROR: Ty = Ty::ConversionError(types::ConversionKind::Sdk);

pub(super) struct Request<'a> {
    pub(super) arg: &'a E,
    pub(super) source: Option<Ty>,
    pub(super) source_hash: bool,
    pub(super) target: Ty,
    pub(super) fallible: bool,
    pub(super) from: bool,
    pub(super) borrowed: bool,
}

// env-common's tuples, Result and wide Rust integers use SDK Error in both
// directions. Option forwards the error type of its item. SDK wrapper
// types such as U256 and Timepoint keep their own ConversionError.
fn conversion_item(ty: &Ty) -> &Ty {
    match ty {
        Ty::Option(item) => item,
        other => other,
    }
}

fn identity(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Void
            | Ty::Bool
            | Ty::U32
            | Ty::I32
            | Ty::U64
            | Ty::I64
            | Ty::U128
            | Ty::I128
            | Ty::Error
            | Ty::Val
            | Ty::Bytes
            | Ty::BytesN(_)
            | Ty::String
    )
}

pub(super) fn sdk_error(ty: &Ty) -> bool {
    matches!(
        conversion_item(ty),
        Ty::Tuple(_) | Ty::Result(..) | Ty::I64 | Ty::U64 | Ty::I128 | Ty::U128
    ) || conversion_item(ty).fixed_bytes().is_some()
}

fn value_error(code: ScErrorCode) -> Expr {
    Expr::call(
        Op::MakeError(ScErrorType::Value as u32),
        vec![Expr::literal(Ty::U32, code as u32)],
        Ty::Error,
    )
}

// soroban-env-common implements From<ConversionError> for Error with
// this one fixed value. Both explicit conversion and ? use it.
pub(super) fn from_conversion_error() -> Expr {
    value_error(ScErrorCode::UnexpectedType)
}

fn encoded_val(value: Expr, fallible: bool) -> Expr {
    if fallible {
        fallible::pair(Expr::literal(Ty::Bool, 1), value, Ty::Val, Ty::Error)
    } else {
        value
    }
}

pub(super) fn inferred_error(t: &syn::Type) -> bool {
    matches!(t, syn::Type::Path(p) if p.path.segments.last().is_some_and(|s|
        matches!(&s.arguments, syn::PathArguments::AngleBracketed(g)
            if matches!(g.args.last(), Some(syn::GenericArgument::Type(syn::Type::Infer(_)))))))
}

pub(super) fn local_result(t: &syn::Type, defs: &Defs) -> Res<Option<Ty>> {
    let syn::Type::Path(path) = t else {
        return Ok(None);
    };
    let last = path.path.segments.last().unwrap();
    if last.ident != "Result" {
        return Ok(None);
    }
    let syn::PathArguments::AngleBracketed(g) = &last.arguments else {
        return Ok(None);
    };
    let mut it = g.args.iter();
    if let (Some(syn::GenericArgument::Type(ok)), Some(syn::GenericArgument::Type(err)), None) =
        (it.next(), it.next(), it.next())
    {
        // Localize the nested success fields as before. An explicit
        // SDK marker is concrete, while _ must accept the error inferred
        // from the initializer. Do not consume a shadowing contract type.
        let inferred = matches!(err, syn::Type::Infer(_));
        if inferred
            || matches!(err, syn::Type::Path(p)
            if p.path.is_ident("ConversionError") && defs.names.parse(err)? == CONVERSION_ERROR)
        {
            let ok = defs.names.parse(ok)?.local(defs);
            ok.valid(defs)?;
            let error = if !inferred || ok == Ty::Error {
                CONVERSION_ERROR
            } else {
                Ty::OpaqueError
            };
            return Ok(Some(Ty::LocalResult(Box::new(ok), Box::new(error))));
        }
    }
    Ok(None)
}

pub(super) fn owner(path: &syn::Path) -> syn::Type {
    let mut p = path.clone();
    p.segments.pop();
    p.segments.pop_punct();
    syn::Type::Path(syn::TypePath {
        qself: None,
        path: p,
    })
}

fn result_target(hint: Option<&Ty>, fallible: bool) -> Res<Ty> {
    if let Some(Ty::LocalResult(ok, _) | Ty::Result(ok, _)) = hint {
        if fallible {
            return Ok(*ok.clone());
        }
    }
    if !fallible {
        return Ok(hint.cloned().unwrap_or(Ty::Val));
    }
    Err("give the conversion a target, e.g. let v: Result<u32, ConversionError> = raw.try_into_val(&env)".into())
}

// Fixed Rust byte arrays already use the SDK byte representation. Convert
// explicitly here, before checking wire types, so other local types still fail
// at the ABI. A slice can have fewer bytes than its backing array.
fn converted(value: Expr, fallible: bool) -> Expr {
    if fallible {
        let ty = value.ty.clone();
        fallible::pair(Expr::literal(Ty::Bool, 1), value, ty, CONVERSION_ERROR)
    } else {
        value
    }
}

pub(super) fn infallible(value: Expr, fallible: bool) -> Expr {
    if !fallible {
        return value;
    }
    let error = Ty::ConversionError(types::ConversionKind::Infallible);
    let result = Ty::LocalResult(Box::new(value.ty.clone()), Box::new(error));
    outcomes::wrap(value, &result)
}

// SDK Symbol::try_from_val(&env, &"name") takes &&str. For a literal the
// exact bytes are available without inspecting a local or running user code.
// In a Wasm guest, env-common falls back to the host for *any* failure of
// the small-symbol encoding. Invalid input aborts in that import, whereas
// a mismatched Val tag still yields a recoverable ConversionError.
fn text_symbol(source: Expr, fallible: bool) -> Res<Expr> {
    let data = source.array_view(Ty::Bytes);
    let [Step::Call(Call {
        op: Op::Data(bytes),
        ..
    })] = data.code.as_slice()
    else {
        return Ok(converted(
            Expr::call(Op::SymbolFromText { short: false }, vec![data], Ty::Symbol),
            fallible,
        ));
    };
    let mut value = Expr::call(Op::Data(bytes.clone()), vec![], Ty::Symbol);
    if !std::str::from_utf8(bytes).is_ok_and(|s| symbol(s).is_ok()) {
        // Make the trap explicit to replay. Emit the actual constructor
        // first so the host reports Value/InvalidInput, not a VM error.
        slices::require(&mut value.code, Expr::literal(Ty::Bool, 0));
    }
    Ok(converted(value, fallible))
}

impl Scope<'_> {
    // The deprecated const fn accepts a borrowed str, including a runtime
    // slice. An invalid constant fails evaluation. An invalid call in an
    // executable branch must trap only when that branch actually runs.
    pub(super) fn short_symbol(&mut self, arg: &E) -> Res<Expr> {
        let source = if self.static_message(arg) {
            self.borrowed_text(arg)?
        } else {
            let value = self.expr(arg, None)?;
            if self.reference_depth(arg) > 0 {
                owned_text::view(value)
            } else {
                value
            }
        };
        if !matches!(source.ty, Ty::Text(_)) {
            return Err("Symbol::short expects a borrowed str".into());
        }
        let data = source.array_view(Ty::Bytes);
        if let [Step::Call(Call {
            op: Op::Data(bytes),
            ..
        })] = data.code.as_slice()
        {
            if soroban_env_common::Symbol::try_from_small_bytes(bytes).is_ok() {
                return Ok(Expr::call(Op::Data(bytes.clone()), vec![], Ty::Symbol));
            }
            if !self.expanding.is_empty() {
                return Err("invalid Symbol::short constant, use at most 9 ASCII letters, digits or underscores".into());
            }
        }
        Ok(Expr::call(
            Op::SymbolFromText { short: true },
            vec![data],
            Ty::Symbol,
        ))
    }

    // Option<Result<Val, E>> contains a local tag for Ok(error). When
    // decoding an actual SDK value, Void selects None before the inner
    // Result can claim it as Ok(Val::VOID).
    fn optional_result_payload(&self, ty: &Ty) -> Option<Ty> {
        let Ty::Option(inner) = ty else { return None };
        self.wire_shape(inner)
            .filter(|wire| matches!(wire, Ty::Result(..)))
    }

    fn decode_result_item(&mut self, decoded: Expr, local: &Ty) -> Res<Expr> {
        let Some(wire) = self.optional_result_payload(local) else {
            return self.coerce_presence(decoded, local);
        };
        let mut code = vec![];
        let item = self.save(decoded, &mut code);
        let inner = outcomes::get(&item, &wire);
        let payload = self.coerce_presence(inner, &wire.local(self.defs))?;
        let yes = outcomes::wrap(payload, local);
        let no = outcomes::absent(None, local);
        Ok(pattern::append(
            code,
            expr::select(outcomes::present(&item), yes, no),
        ))
    }

    fn array_from_val(
        &mut self,
        source: Expr,
        target: Ty,
        fixed: Ty,
        fallible: bool,
        lookup: bool,
    ) -> Expr {
        let decode = |v| Expr::call(Op::Convert, vec![v], fixed.clone()).array_view(target.clone());
        if !fallible {
            return decode(source);
        }
        // env-common implements TryFromVal<Val> for [u8; N] with an
        // Error payload. A bad tag and a bad length have distinct codes.
        let mut code = vec![];
        let raw = self.save(source, &mut code);
        // Keep lookup presence distinct from the serialized value:
        // an existing Void in Vec<Option<[u8; N]>> is Ok(Some(None)).
        let item = decode(raw.clone());
        let found = if lookup {
            outcomes::wrap(item, &target.clone().optional())
        } else {
            item
        };
        let result = found.ty.clone().outcome(Some(&Ty::Error), self.defs);
        let fail = |code| outcomes::absent(Some(value_error(code)), &result);
        let accepts = |ty| Expr::call(Op::Accepts(ty), vec![raw.clone()], Ty::Bool);
        let error = expr::select(
            accepts(Ty::Bytes),
            fail(ScErrorCode::UnexpectedSize),
            fail(ScErrorCode::UnexpectedType),
        );
        let checked = expr::select(
            accepts(fixed.clone()),
            outcomes::wrap(found, &result),
            error,
        );
        numbers::prefix(code, checked)
    }

    // For Result<T, E> a known code is a successfully decoded Err(E).
    // An unknown one retains the complete SDK Error as the conversion
    // failure. Integers reject *every* mismatched tag as UnexpectedType,
    // including an Error word that would survive Result conversion.
    pub(super) fn try_with_error(&mut self, raw: Expr, target: Ty, checked: bool) -> Res<Expr> {
        if let Some(wire) = target.byte_carrier() {
            return Ok(self.array_from_val(raw, target, wire, true, checked));
        }
        let mut code = vec![];
        let word = self.save(raw, &mut code);
        let local = target.clone().local(self.defs);
        let reply = self.optional_reply(&local);
        let target = reply.clone().unwrap_or(target);
        let accepted = Expr::call(Op::Accepts(target.clone()), vec![word.clone()], Ty::Bool);
        let failure = self.conversion_failure(&word, &target);
        let decoded = Expr::call(Op::Convert, vec![word], target);
        let item = if reply.is_some() {
            self.convert_optional_reply(decoded, &local)?
        } else {
            self.decode_result_item(decoded, &local)?
        };
        let found = if checked {
            outcomes::wrap(item, &local.optional())
        } else {
            item
        };
        let outer = found.ty.clone().outcome(Some(&Ty::Error), self.defs);
        let success = outcomes::wrap(found, &outer);
        let rejected = outcomes::absent(Some(failure), &outer);
        Ok(pattern::append(
            code,
            expr::select(accepted, success, rejected),
        ))
    }

    // Byte-backed SDK wrappers implement IntoVal<Env, BytesN<N>> directly.
    // There is no corresponding FromVal or fallible implementation. Keep
    // this separate from the blanket conversions through TryFromVal.
    pub(super) fn sdk_trait_value(&mut self, op: &str, source: Expr, target: Ty) -> Res<Expr> {
        if self.is_digest(&source) {
            if op == "into_val" && target == Ty::BytesN(32) {
                return Ok(Self::hash_bytes(source));
            }
            if op != "into_val" || target != Ty::Val {
                return Err("Hash<32> implements IntoVal for Val and BytesN<32>. Call .to_bytes() for byte conversions".into());
            }
        }
        if let ("into_val", Ty::Curve(kind), Ty::BytesN(_)) = (op, &source.ty, &target) {
            if kind.wire() != target {
                return Err(format!("no IntoVal conversion from {kind:?} to {target:?}"));
            }
            return self.wrapper_method(*kind, source, "into_bytes", vec![]);
        }
        self.convert_with(op, source, target)
    }

    pub(super) fn convert_sdk(&mut self, source: Expr, target: Ty, fallible: bool) -> Res<Expr> {
        let op = if fallible {
            "try_from_val"
        } else if target == Ty::Val {
            "into_val"
        } else {
            "from_val"
        };
        self.convert_with(op, source, target)
    }

    fn convert_with(&mut self, op: &str, source: Expr, target: Ty) -> Res<Expr> {
        target.valid(self.defs)?;
        if self.defs.has_conversion_pair(&source.ty, &target) {
            return self.user_conversion(op, source, target);
        }
        let fallible = matches!(op, "try_from_val" | "try_into_val");
        if (self.defs.composite_payload(&source.ty) || self.defs.composite_payload(&target))
            && !matches!((&source.ty,&target), (Ty::Tuple(_),Ty::Vec(t)) if **t==Ty::Val)
        {
            return self.composite_conversion(source, target, fallible);
        }
        if source.ty == Ty::Val {
            if let Some(wire) = target.byte_carrier() {
                return Ok(self.array_from_val(source, target, wire, fallible, false));
            }
        }
        if target == Ty::Val {
            if let Ty::Option(t) = &source.ty {
                if storage::borrowed(t) {
                    // env-common's Option forwards the payload error type.
                    // Text, byte slices and tuples all use SDK Error, and
                    // None must never project or convert the missing value.
                    let wire = self.sdk_value_wire(source)?;
                    return Ok(encoded_val(wire.expect(&Ty::Val)?, fallible));
                }
                if let Some(fixed) = t.fixed_bytes() {
                    let wire = source.array_view(Ty::Option(Box::new(fixed)));
                    return Ok(encoded_val(wire.expect(&Ty::Val)?, fallible));
                }
            }
            if let Some(wire) = self.optional_reply(&source.ty) {
                let reply = self.convert_optional_reply(source, &wire)?;
                return Ok(encoded_val(reply.expect(&Ty::Val)?, fallible));
            }
        }
        if source.ty == Ty::Val && matches!(target, Ty::Result(..)) {
            let local = target.clone().local(self.defs);
            if let Some(wire) = self.optional_reply(&local) {
                if fallible {
                    return self.try_with_error(source, target, false);
                }
                let reply = Expr::call(Op::Convert, vec![source], wire);
                return self.convert_optional_reply(reply, &local);
            }
        }
        match (&source.ty, &target) {
            (Ty::Tuple(_) | Ty::Void, Ty::Array(t, n)) if **t == Ty::Val => {
                return self.tuple_to_words(source, *n, fallible);
            }
            (Ty::Array(t, n), Ty::Tuple(_) | Ty::Void) if **t == Ty::Val => {
                let count = *n;
                return self.tuple_from_words(source, &target, count, fallible);
            }
            (Ty::Array(elem, n), Ty::BytesN(m)) | (Ty::BytesN(m), Ty::Array(elem, n))
                if **elem == Ty::U8 =>
            {
                if n != m {
                    return Err("a byte array and BytesN must have the same length".into());
                }
                return Ok(converted(source.array_view(target), fallible));
            }
            (Ty::Array(elem, _) | Ty::Slice(elem, _), Ty::Bytes | Ty::Val) if **elem == Ty::U8 => {
                let bytes = source.array_view(Ty::Bytes);
                return Ok(if target == Ty::Val {
                    encoded_val(bytes.expect(&target)?, fallible)
                } else {
                    converted(bytes, fallible)
                });
            }
            (Ty::Text(_), Ty::Symbol) => return text_symbol(source, fallible),
            (Ty::Text(_), Ty::Bytes) => {
                return Ok(converted(source.array_view(Ty::Bytes), fallible))
            }
            (Ty::Text(_), Ty::String | Ty::Val) => {
                let string = source.expect(&Ty::String)?;
                return Ok(if target == Ty::Val {
                    encoded_val(string.expect(&target)?, fallible)
                } else {
                    converted(string, fallible)
                });
            }
            _ => {}
        }
        let source = if matches!(source.ty, Ty::Tuple(_))
            && (target == Ty::Val || matches!(&target, Ty::Vec(t) if **t == Ty::Val))
        {
            self.tuple_wire(source)?
        } else {
            self.wire_value(source)?
        };
        if target == Ty::Val {
            if let Some(wire) = self.optional_result_payload(&source.ty) {
                // Forward the exact inner word, even for Some(Ok(Void)).
                // SDK Option serialization has no separate presence byte.
                let mut code = vec![];
                let item = self.save(source, &mut code);
                let inner = outcomes::get(&item, &wire.clone().local(self.defs));
                let yes = self.coerce_presence(inner, &wire)?.expect(&Ty::Val)?;
                let no = Expr::void().expect(&Ty::Val)?;
                let value = expr::select(outcomes::present(&item), yes, no);
                return Ok(pattern::append(code, encoded_val(value, fallible)));
            }
        }
        let target = match self.wire_shape(&target) {
            // Inferred destinations are private Rust types. Validate
            // tagged records against their SDK layout, then restore the
            // local fields only on a successful conversion.
            Some(wire) if !matches!(target, Ty::LocalOption(_)) => wire,
            _ => self
                .optional_result_payload(&target)
                .map(|item| Ty::Option(Box::new(item)))
                .unwrap_or(target),
        };
        // Composite byte arrays have Bytes representations, including
        // inside Option/Result. Keep the original destination when
        // decoding: [u8; N] reports Value/UnexpectedSize for a bad width
        // whereas BytesN<N> would only produce ConversionError.
        let source = if target == Ty::Val && matches!(source.ty, Ty::Option(_) | Ty::Result(..)) {
            match source.ty.client_bytes() {
                Some(wire) => source.array_view(wire),
                None => source,
            }
        } else {
            source
        };
        source.ty.wire_safe()?;
        if source.ty == Ty::Val {
            target.sdk_member()?;
            target.general_value()?;
        } else {
            target.wire_safe()?;
        }
        // sdk::Vec gives the same VecObject a new element type. A malformed
        // item is observed only on access. Reinterpreting another typed Vec
        // or a Map requires an explicit intermediate Val.
        if let (Ty::Vec(a), Ty::Vec(b)) = (&source.ty, &target) {
            if **a != Ty::Val && **b != Ty::Val {
                return Err("retype SDK vectors through Vec<Val> or Val, e.g. Vec::<u32>::from_val(&env, &&raw) for raw: Vec<Val>".into());
            }
            return Ok(infallible(source.array_view(target), fallible));
        }
        if matches!((&source.ty, &target), (Ty::Map(..), Ty::Map(..))) {
            return Err(
                "retype an SDK map through Val, e.g. Map::<u32,i32>::from_val(&env, &map.to_val())"
                    .into(),
            );
        }
        // These SDK impls copy the original. Passing via Val would
        // invent a fallible decode (and the wrong error for wide words).
        if source.ty == target {
            if identity(&target) {
                return Ok(converted(source, fallible));
            }
            return Err("this type has no identity SDK conversion. Use clone()".into());
        }
        if target == Ty::Val && matches!(conversion_item(&source.ty), Ty::Map(..)) {
            return Ok(infallible(source.expect(&Ty::Val)?, fallible));
        }
        if matches!(&target, Ty::Vec(t) if **t == Ty::Val)
            && matches!(source.ty, Ty::Void | Ty::Tuple(_))
        {
            let vec = self.method(source, "into_val", vec![], Some(&target))?;
            return Ok(converted(vec, fallible));
        }
        if source.ty != Ty::Val
            && target != Ty::Val
            && !matches!(
                (&source.ty, &target),
                (Ty::BytesN(_), Ty::Bytes) | (Ty::Bytes, Ty::BytesN(_))
            )
        {
            match (&source.ty, &target) {
                (Ty::Address, Ty::MuxedAddress) => {
                    return Err("use MuxedAddress::from(&address) instead of IntoVal".into());
                }
                (Ty::MuxedAddress, Ty::Address) => {
                    return Err("use destination.address() for the base address or Address::try_from_val(&env, &destination.to_val()) to require an ordinary address".into());
                }
                _ => {}
            }
            return Err(format!(
                "cannot convert {:?} to {target:?} using the SDK",
                source.ty
            ));
        }
        let typed_encoding = target == Ty::Val && sdk_error(&source.ty);
        let value = source.expect(&Ty::Val)?;
        if target == Ty::Error && fallible {
            return Ok(self.error_from_val(value));
        }
        if typed_encoding {
            return Ok(encoded_val(value, fallible));
        }
        if fallible {
            self.try_value(value, target, false)
        } else if target == Ty::Val {
            Ok(value)
        } else {
            Ok(Expr::call(Op::Convert, vec![value], target))
        }
    }

    fn sdk_argument(&mut self, arg: &E, target: &Ty, method: bool) -> Res<Expr> {
        let value = self.expr(arg, None)?;
        // The reverse blanket implementation takes &Vec<Val> as the
        // source. FromVal takes a reference to that source as well.
        if matches!((&value.ty, target), (Ty::Vec(a), Ty::Vec(b)) if **a == Ty::Val && **b != Ty::Val)
            && self.reference_depth(arg) < if method { 1 } else { 2 }
        {
            return Err("borrow a Vec<Val> for a typed view, e.g. Vec::<u32>::from_val(&env, &&raw) or (&raw).into_val(&env)".into());
        }
        Ok(value)
    }

    pub(super) fn conversion_call(
        &mut self,
        c: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let E::Path(f) = c.func.as_ref() else {
            return Ok(None);
        };
        if let Some(value) = self.qualified_unwrap(c, f, hint)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.qualified_borrow(c, f, hint)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.qualified_conversion(c, f, hint)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.collection_constructor(c, f, hint)? {
            return Ok(Some(value));
        }
        if let Some(value) = self.qualified_xdr(c, f, hint)? {
            return Ok(Some(value));
        }
        if f.qself.is_none()
            && f.path.segments.len() == 2
            && f.path.segments[0].ident == "InvokeError"
            && f.path.segments[1].ident == "Contract"
            && !self.defs.types.contains_key("InvokeError")
        {
            count("InvokeError::Contract", c.args.len(), 1)?;
            let code = self.expr(&c.args[0], Some(&Ty::U32))?;
            return Ok(Some(Expr::call(
                Op::MakeError(ScErrorType::Contract as u32),
                vec![code],
                Ty::InvokeError,
            )));
        }
        if let Some(q) = &f.qself {
            // A private array or tuple has no bare owner in expression
            // position. The trait also accepts an explicitly named owner.
            let segments = &f.path.segments;
            if segments
                .last()
                .is_some_and(|s| s.ident == "from_xdr" && s.arguments.is_none())
                && ((q.position == 0 && segments.len() == 1)
                    || (q.as_token.is_some()
                        && segments.len() == 2
                        && segments[0].ident == "FromXdr"
                        && segments[0].arguments.is_none()))
            {
                count("from_xdr", c.args.len(), 2)?;
                self.require_env(c.args.first())?;
                let target = self.defs.names.parse(&q.ty)?;
                return self.decode_xdr(&c.args[0], &c.args[1], target).map(Some);
            }
            // Unnamed owners can use <[u8; N]>::method or
            // <(A, B)>::method. Let unrelated tuple methods fall through.
            let tuple = matches!(&*q.ty, syn::Type::Tuple(_))
                && segments.first().is_some_and(|m| {
                    m.arguments.is_none() && (m.ident == "from_val" || m.ident == "try_from_val")
                });
            if q.position != 0
                || segments.len() != 1
                || (!tuple && !matches!(&*q.ty, syn::Type::Array(_)))
            {
                return Ok(None);
            }
            let method = &f.path.segments[0];
            let fallible = method.ident == "try_from_val";
            if !method.arguments.is_none() || (!fallible && method.ident != "from_val") {
                return Err(format!("unsupported array function {}. For a Val, use <[u8; N]>::from_val or try_from_val", method.ident));
            }
            count("array or tuple conversion", c.args.len(), 2)?;
            self.require_env(c.args.first())?;
            let target = self.defs.names.parse(&q.ty)?;
            let source = self.expr(&c.args[1], None)?;
            return self.convert_sdk(source, target, fallible).map(Some);
        }
        if f.path.segments.len() != 2 {
            return Ok(None);
        }
        let op = f.path.segments.last().unwrap();
        if !op.arguments.is_none() {
            return Ok(None);
        }
        let name = op.ident.to_string();
        let owner_name = f.path.segments[0].ident.to_string();
        let trait_call = matches!(
            owner_name.as_str(),
            "TryFromVal" | "FromVal" | "FromXdr" | "IntoVal" | "TryIntoVal"
        );
        if name == "from_xdr" {
            if trait_call && owner_name != "FromXdr" {
                return Err("qualify from_xdr with the SDK FromXdr trait".into());
            }
            if !trait_call
                && self
                    .defs
                    .inherent
                    .get(&name)
                    .is_some_and(|owners| owners.contains_key(&owner_name))
                && !self.defs.names.sdk_implementation("FromXdr", &owner_name)
            {
                return Ok(None);
            }
        }
        let (fallible, env_first) = match name.as_str() {
            "from_val" => (false, true),
            "try_from_val" | "from_xdr" => (true, true),
            "into_val" if trait_call => (false, false),
            "try_into_val" if trait_call => (true, false),
            _ => return Ok(None),
        };
        count(&name, c.args.len(), 2)?;
        let (env, arg) = if env_first {
            (&c.args[0], &c.args[1])
        } else {
            (&c.args[1], &c.args[0])
        };
        self.require_env(Some(env))?;
        let target = if trait_call {
            result_target(hint, fallible)?
        } else if f.path.segments[0].arguments.is_none()
            && matches!(owner_name.as_str(), "Vec" | "Map" | "BytesN")
            && !self.defs.types.contains_key(&owner_name)
            && !self.defs.names.aliases.contains_key(&owner_name)
        {
            // A bare SDK owner can take its parameters from the result.
            // Never erase a written width, alias or element type.
            let inferred = result_target(hint, fallible)?;
            if !matches!(
                (owner_name.as_str(), &inferred),
                ("Vec", Ty::Vec(_)) | ("Map", Ty::Map(..)) | ("BytesN", Ty::BytesN(_))
            ) {
                return Err(format!(
                    "give {owner_name}::{name} a matching {owner_name} target"
                ));
            }
            inferred
        } else {
            self.defs.names.parse(&owner(&f.path))?
        };
        if name == "from_xdr" {
            return self.decode_xdr(env, arg, target).map(Some);
        }
        let raw = self.sdk_argument(arg, &target, false)?;
        if target == Ty::Symbol
            && matches!(raw.ty, Ty::Text(_))
            && !matches!(borrows::strip(arg), E::Reference(_))
        {
            return Err("borrow the &str when converting to Symbol, e.g. &\"approve\"".into());
        }
        self.sdk_trait_value(&name, raw, target).map(Some)
    }

    fn decode_xdr(&mut self, env: &E, arg: &E, target: Ty) -> Res<Expr> {
        if self.defs.sdk_extension("FromXdr", &target) {
            self.service_receiver("Env", env)?;
            if self.reference_depth(arg) == 0 {
                return Err("borrow the Bytes argument of FromXdr::from_xdr".into());
            }
            let bytes = self.expr(arg, Some(&Ty::Bytes))?;
            return self.extension_body(&target, "from_xdr", Some(bytes));
        }
        // Malformed XDR traps at the host. Well-formed XDR with an
        // incompatible type follows that type's TryFromVal error path.
        let bytes = self.expr(arg, Some(&Ty::Bytes))?;
        let raw = host_expr("deserialize_from_bytes", vec![bytes], Ty::Val);
        self.convert_sdk(raw, target, true)
    }

    pub(super) fn conversion_method(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        if m.method == "unwrap_infallible" || m.method == "expect_optimized" {
            let id = m.method.to_string();
            if m.turbofish.is_some() {
                return Err(format!("{id} takes no type arguments"));
            }
            count(&id, m.args.len(), usize::from(id == "expect_optimized"))?;
            return self
                .sdk_unwrap(&id, &m.receiver, m.args.first(), None, hint)
                .map(Some);
        }
        if m.turbofish.is_some() {
            if m.method == "unwrap_optimized" {
                return Err("unwrap_optimized takes no type arguments".into());
            }
            return Ok(None);
        }
        let fallible = m.method == "try_into_val";
        if fallible || m.method == "into_val" && !m.args.is_empty() {
            count(&m.method.to_string(), m.args.len(), 1)?;
            self.require_env(m.args.first())?;
            let target = result_target(hint, fallible)?;
            let value = self.sdk_argument(&m.receiver, &target, true)?;
            return self
                .sdk_trait_value(&m.method.to_string(), value, target)
                .map(Some);
        }
        // A type annotation on the unwrapped value also fixes the target
        // of try_into_val. Keep the fallible result local in all other cases.
        if matches!(m.method.to_string().as_str(), "unwrap" | "unwrap_optimized")
            && m.args.is_empty()
        {
            if let (Some(target), E::MethodCall(inner)) = (hint, m.receiver.as_ref()) {
                if inner.method == "try_into_val" {
                    let hint = Ty::LocalResult(Box::new(target.clone()), Box::new(Ty::OpaqueError));
                    if let Some(local) = self.conversion_method(inner, Some(&hint))? {
                        return self.method(local, "unwrap", vec![], Some(target)).map(Some);
                    }
                }
            }
        }
        Ok(None)
    }
}
