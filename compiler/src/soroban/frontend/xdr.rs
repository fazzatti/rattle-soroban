//! Compile-time queries on the SDK's no-alloc XDR definitions. Fields in a
//! constructed union still evaluate exactly once, in lexical order. Raw XDR
//! values never masquerade as host objects in the Soroban ABI.
use super::*;
use quote::ToTokens;
use stellar_xdr::{ScErrorCode, ScErrorType, ScValType, VERSION, XDR_FILES_SHA256};

fn text(s: &str) -> Expr {
    Expr::call(Op::Data(s.as_bytes().to_vec()), vec![], Ty::String)
}

fn is_path(e: &E, name: &str) -> bool {
    path(e).is_ok_and(|p| p == name)
}

fn variants(e: &E) -> Option<String> {
    let E::Path(p) = e else { return None };
    let Some(q) = &p.qself else {
        return path(e).ok();
    };
    let mut parts = p.path.segments.iter();
    let tr = parts.next()?;
    let member = parts.next()?;
    if q.position != 1
        || parts.next().is_some()
        || tr.ident != "Variants"
        || member.ident != "variants"
        || !member.arguments.is_none()
    {
        return None;
    }
    let syn::PathArguments::AngleBracketed(args) = &tr.arguments else {
        return None;
    };
    let syn::Type::Path(owner) = q.ty.as_ref() else {
        return None;
    };
    let owner = owner.path.get_ident()?.to_string();
    let expected = match owner.as_str() {
        "ScVal" => "ScValType",
        "ScError" => "ScErrorType",
        other => other,
    };
    if args.args.len() != 1
        || !matches!(args.args.first(), Some(syn::GenericArgument::Type(syn::Type::Path(p))) if p.path.is_ident(expected))
    {
        return None;
    }
    Some(format!("{owner}::variants"))
}

// Union discriminants and their enum share the same ordered table. The
// SDK exposes both typed variants and their names. Keep the distinction
// until an actual string, numeric cast or typed error argument is requested.
fn table(e: &E) -> Option<(&'static str, &'static [&'static str], bool)> {
    let id = path(e).ok()?;
    let (owner, key) = id.split_once("::")?;
    let names = match key {
        "VARIANTS" => false,
        "VARIANTS_STR" => true,
        _ => return None,
    };
    let (ty, entries): (_, &[&str]) = match owner {
        "ScVal" | "ScValType" => ("ScValType", &ScValType::VARIANTS_STR),
        "ScError" | "ScErrorType" => ("ScErrorType", &ScErrorType::VARIANTS_STR),
        "ScErrorCode" => ("ScErrorCode", &ScErrorCode::VARIANTS_STR),
        _ => return None,
    };
    Some((ty, entries, names))
}

fn indexed(i: &syn::ExprIndex, names: bool) -> Res<Option<(&'static str, &'static str)>> {
    let Some((ty, entries, kind)) = table(&i.expr) else {
        return Ok(None);
    };
    if names != kind {
        return Ok(None);
    }
    let name = entries
        .get(unsigned(&i.index)? as usize)
        .ok_or("XDR variant index out of range")?;
    Ok(Some((ty, name)))
}

fn variant_path(e: &E) -> Res<Option<String>> {
    if let E::Index(i) = e {
        return Ok(indexed(i, false)?.map(|(ty, name)| format!("{ty}::{name}")));
    }
    Ok(path(e).ok())
}

pub(super) fn variant_tag(e: &E) -> Res<Option<(&'static str, i32)>> {
    Ok(variant_path(e)?.and_then(|name| enum_tag(&name)))
}

fn metadata(e: &E) -> Res<Option<Expr>> {
    match e {
        E::Index(i) => Ok(indexed(i, true)?.map(|(_, name)| text(name))),
        E::Field(f) if is_path(&f.base, "xdr::VERSION") => {
            let s = match f.member.to_token_stream().to_string().as_str() {
                "pkg" => VERSION.pkg,
                "rev" => VERSION.rev,
                "xdr" => VERSION.xdr,
                _ => return Err("expected VERSION.pkg, .rev or .xdr".into()),
            };
            Ok(Some(text(s)))
        }
        E::Field(f) => {
            let E::Index(i) = f.base.as_ref() else {
                return Ok(None);
            };
            if !is_path(&i.expr, "xdr::XDR_FILES_SHA256") {
                return Ok(None);
            }
            let entry = XDR_FILES_SHA256
                .get(unsigned(&i.index)? as usize)
                .ok_or("XDR_FILES_SHA256 index out of range")?;
            Ok(Some(text(
                match f.member.to_token_stream().to_string().as_str() {
                    "0" => entry.0,
                    "1" => entry.1,
                    _ => return Err("expected an XDR file name or digest".into()),
                },
            )))
        }
        E::MethodCall(m) if m.method == "len" || m.method == "is_empty" || m.method == "count" => {
            let size = match m.receiver.as_ref() {
                e if is_path(e, "xdr::XDR_FILES_SHA256") && m.method != "count" => {
                    XDR_FILES_SHA256.len()
                }
                E::Path(_) if m.method != "count" => {
                    let Some((_, entries, _)) = table(&m.receiver) else {
                        return Ok(None);
                    };
                    entries.len()
                }
                E::Field(f)
                    if is_path(&f.base, "xdr::VERSION")
                        && f.member == syn::parse_quote!(features)
                        && m.method != "count" =>
                {
                    VERSION.features.len()
                }
                E::Call(call) => {
                    let Some(id) = variants(&call.func) else {
                        return Ok(None);
                    };
                    let n = match id.as_str() {
                        "ScVal::variants" | "ScValType::variants" => ScValType::VARIANTS.len(),
                        "ScError::variants" | "ScErrorType::variants" => {
                            ScErrorType::VARIANTS.len()
                        }
                        "ScErrorCode::variants" => ScErrorCode::VARIANTS.len(),
                        _ => return Ok(None),
                    };
                    count(&id, call.args.len(), 0)?;
                    n
                }
                _ => return Ok(None),
            };
            count(&m.method.to_string(), m.args.len(), 0)?;
            Ok(Some(if m.method == "is_empty" {
                Expr::literal(Ty::Bool, u8::from(size == 0))
            } else {
                Expr::literal(Ty::U32, size)
            }))
        }
        _ => Ok(None),
    }
}

fn inner(e: &E) -> &E {
    match e {
        E::Reference(r) if r.mutability.is_none() => &r.expr,
        _ => e,
    }
}

fn inquiry<'a>(e: &'a E, method: &str, qualified: &str) -> Res<Option<&'a E>> {
    match e {
        E::MethodCall(m) if m.method == method => {
            let receiver = inner(&m.receiver);
            let base = if let E::Call(c) = receiver {
                &*c.func
            } else {
                receiver
            };
            let Some(id) = variant_path(base)? else {
                return Ok(None);
            };
            if !id.split_once("::").is_some_and(|(owner, _)| {
                matches!(
                    owner,
                    "ScVal" | "ScValType" | "ScError" | "ScErrorType" | "ScErrorCode"
                )
            }) {
                return Ok(None);
            }
            count(method, m.args.len(), 0)?;
            Ok(Some(receiver))
        }
        E::Call(c) if is_path(&c.func, qualified) => {
            count(qualified, c.args.len(), 1)?;
            Ok(Some(inner(&c.args[0])))
        }
        _ => Ok(None),
    }
}

fn error_variant(e: &E, owner: &str) -> Res<u32> {
    let id = variant_path(e)?.ok_or("expected a name")?;
    enum_tag(&id)
        .filter(|_| id.starts_with(owner))
        .map(|(_, n)| n as u32)
        .ok_or_else(|| format!("expected an {owner} variant"))
}

pub(super) fn enum_tag(id: &str) -> Option<(&'static str, i32)> {
    let (owner, variant) = id.split_once("::")?;
    macro_rules! tag {
        ($ty:ty) => {
            <$ty>::VARIANTS
                .into_iter()
                .find(|t| t.name() == variant)
                .map(|t| (t.name(), t as i32))
        };
    }
    match owner {
        "ScValType" => tag!(ScValType),
        "ScErrorType" => tag!(ScErrorType),
        "ScErrorCode" => tag!(ScErrorCode),
        _ => None,
    }
}

impl Scope<'_> {
    pub(super) fn xdr_helper(&mut self, operation: &str, args: &[&E]) -> Res<Expr> {
        let (wide, high, part) = match operation {
            "u128_from_pieces" => (Ty::U128, Ty::U64, None),
            "i128_from_pieces" => (Ty::I128, Ty::I64, None),
            "u128_lo" | "u128_hi" => (Ty::U128, Ty::U64, Some(operation == "u128_hi")),
            "i128_lo" | "i128_hi" => (Ty::I128, Ty::I64, Some(operation == "i128_hi")),
            _ => return Err(format!("unknown XDR integer function {operation}")),
        };
        let shift = Expr::literal(Ty::U32, 64);
        if let Some(top) = part {
            count(operation, args.len(), 1)?;
            let mut value = self.expr(args[0], Some(&wide))?;
            if top {
                value = self.arithmetic(">>", value, shift)?;
            }
            return Ok(Expr::call(
                Op::IntCast,
                vec![value],
                if top { high } else { Ty::U64 },
            ));
        }
        count(operation, args.len(), 2)?;
        let hi = self.expr(args[0], Some(&high))?;
        let lo = self.expr(args[1], Some(&Ty::U64))?;
        let shifted =
            self.arithmetic("<<", Expr::call(Op::IntCast, vec![hi], wide.clone()), shift)?;
        self.arithmetic("|", shifted, Expr::call(Op::IntCast, vec![lo], wide))
    }

    pub(super) fn xdr_query(&mut self, e: &E) -> Res<Option<Expr>> {
        if let E::Call(c) = e {
            if !self.defs.types.contains_key("ScError")
                && path(&c.func).is_ok_and(|p| p.starts_with("ScError::"))
            {
                let (kind, payload) = self.error_parts(c)?;
                return Ok(Some(
                    Expr::call(Op::MakeError(kind as u32), vec![payload], Ty::Error)
                        .array_view(Ty::ScError),
                ));
            }
        }
        if let Some(value) = Self::codec_error(e)? {
            return Ok(Some(value));
        }
        if let Some(v) = metadata(e)? {
            return Ok(Some(v));
        }
        if let E::MethodCall(m) = e {
            if m.method == "is_ok" || m.method == "is_err" {
                if let Some(value) = inquiry(&m.receiver, "validate", "Validate::validate")? {
                    count(&m.method.to_string(), m.args.len(), 0)?;
                    let mut code = vec![];
                    let (_, valid) = self.scval(value, &mut code)?;
                    code.extend(
                        Expr::literal(Ty::Bool, u8::from(valid == (m.method == "is_ok"))).code,
                    );
                    return Ok(Some(Expr { ty: Ty::Bool, code }));
                }
            }
        }
        let (value, name) = if let Some(v) = inquiry(e, "name", "Name::name")? {
            (v, true)
        } else if let Some(v) = inquiry(e, "discriminant", "Discriminant::discriminant")? {
            (v, false)
        } else {
            return Ok(None);
        };
        let mut code = vec![];
        let (label, tag) = match value {
            _ if name && variant_tag(value)?.is_some() => variant_tag(value)?.unwrap(),
            E::Call(c) if path(&c.func)?.starts_with("ScError::") => {
                let t = self.scerror(c, &mut code)?;
                (t.name(), t as i32)
            }
            _ => {
                let (t, _) = self.scval(value, &mut code)?;
                (t.name(), t as i32)
            }
        };
        let result = if name {
            text(label)
        } else {
            Expr::literal(Ty::I32, tag)
        };
        code.extend(result.code);
        Ok(Some(Expr {
            ty: result.ty,
            code,
        }))
    }

    fn discard_fields(
        &mut self,
        value: &E,
        owner: &str,
        fields: &[(&str, Ty)],
        code: &mut Code,
    ) -> Res<()> {
        let E::Struct(s) = value else {
            return Err(format!("expected {owner} fields"));
        };
        if !s.path.is_ident(owner) || s.rest.is_some() {
            return Err(format!("expected a complete {owner}"));
        }
        let mut remaining: BTreeMap<_, _> = fields.iter().cloned().collect();
        for f in &s.fields {
            let key = f.member.to_token_stream().to_string();
            let ty = remaining
                .remove(key.as_str())
                .ok_or_else(|| format!("invalid or duplicate {owner} field {key}"))?;
            code.extend(self.expr(&f.expr, Some(&ty))?.code);
            code.push(Step::Drop);
        }
        if !remaining.is_empty() {
            return Err(format!("missing {owner} field"));
        }
        Ok(())
    }

    // xdr::Error and the SDK Error are different Rust types. Only the
    // latter can cross the guest boundary. Keep exact unit variants until
    // the SDK turns them into a category and code.
    pub(super) fn codec_error(arg: &E) -> Res<Option<Expr>> {
        let Ok(id) = path(arg) else { return Ok(None) };
        let Some(name) = id.strip_prefix("xdr::Error::") else {
            return Ok(None);
        };
        let index = match name {
            "Invalid" => 0,
            "Unsupported" => 1,
            "LengthExceedsMax" => 2,
            "LengthMismatch" => 3,
            "NonZeroPadding" => 4,
            "DepthLimitExceeded" => 5,
            "LengthLimitExceeded" => 6,
            _ => return Err(format!("unsupported guest XDR error {id}")),
        };
        Ok(Some(
            Expr::literal(Ty::U32, index).array_view(Ty::CodecError),
        ))
    }

    fn scerror(&mut self, c: &syn::ExprCall, code: &mut Code) -> Res<ScErrorType> {
        let (ty, payload) = self.error_parts(c)?;
        if ty == ScErrorType::Contract {
            code.extend(payload.code);
            code.push(Step::Drop);
        }
        Ok(ty)
    }

    fn error_parts(&mut self, c: &syn::ExprCall) -> Res<(ScErrorType, Expr)> {
        let id = path(&c.func)?;
        count(&id, c.args.len(), 1)?;
        let ty = ScErrorType::VARIANTS
            .into_iter()
            .find(|t| id.strip_prefix("ScError::") == Some(t.name()))
            .ok_or("expected an ScError variant")?;
        let value = if ty == ScErrorType::Contract {
            self.expr(&c.args[0], Some(&Ty::U32))?
        } else {
            Expr::literal(Ty::U32, error_variant(&c.args[0], "ScErrorCode")?)
        };
        Ok((ty, value))
    }

    pub(super) fn sdk_error(&mut self, method: &str, args: &[&E]) -> Res<Expr> {
        let (kind, code) = match (method, args) {
            ("from_contract_error", [code]) => (
                ScErrorType::Contract as u32,
                self.expr(code, Some(&Ty::U32))?,
            ),
            ("from_type_and_code", [kind, code]) => (
                error_variant(kind, "ScErrorType")?,
                Expr::literal(Ty::U32, error_variant(code, "ScErrorCode")?),
            ),
            ("from_scerror", [value]) => {
                return Ok(self.expr(value, Some(&Ty::ScError))?.array_view(Ty::Error));
            }
            _ => {
                return Err(concat!(
                    "expected Error::from_contract_error(code), ",
                    "Error::from_type_and_code(type, code) or Error::from_scerror(variant)"
                )
                .into());
            }
        };
        Ok(Expr::call(Op::MakeError(kind), vec![code], Ty::Error))
    }

    pub(super) fn error_query(&self, value: Expr, method: &str, args: &[&E]) -> Res<Expr> {
        count(method, args.len(), usize::from(method != "get_code"))?;
        if method == "is_type" {
            let kind = error_variant(args[0], "ScErrorType")?;
            return Ok(Expr::call(Op::ErrorIs(kind), vec![value], Ty::Bool));
        }
        let code = Expr::call(Op::ErrorCode, vec![value], Ty::U32);
        if method == "is_code" {
            self.arithmetic(
                "==",
                code,
                Expr::literal(Ty::U32, error_variant(args[0], "ScErrorCode")?),
            )
        } else {
            Ok(code)
        }
    }

    // In the default Wasm SDK there is no allocator for VecM. Absent
    // containers are invalid. Do not assume anything about unseen children.
    pub(super) fn scval(&mut self, arg: &E, code: &mut Code) -> Res<(ScValType, bool)> {
        let arg = inner(arg);
        let E::Call(call) = arg else {
            return match path(arg)?.as_str() {
                "ScVal::Void" => Ok((ScValType::Void, true)),
                "ScVal::LedgerKeyContractInstance" => {
                    Ok((ScValType::LedgerKeyContractInstance, true))
                }
                _ => Err("expected an ScVal constructor".into()),
            };
        };
        let variant = path(&call.func)?;
        count(&variant, call.args.len(), 1)?;
        let tag = ScValType::VARIANTS
            .into_iter()
            .find(|t| variant.strip_prefix("ScVal::") == Some(t.name()))
            .ok_or("expected a scalar ScVal constructor")?;
        let value = &call.args[0];
        let primitive = match tag {
            ScValType::Vec | ScValType::Map if is_path(value, "None") => return Ok((tag, false)),
            ScValType::Bool => Some(Ty::Bool),
            ScValType::I32 => Some(Ty::I32),
            ScValType::U32 => Some(Ty::U32),
            ScValType::I64 => Some(Ty::I64),
            ScValType::U64 => Some(Ty::U64),
            ScValType::Duration | ScValType::Timepoint => {
                let name = if tag == ScValType::Duration {
                    "Duration"
                } else {
                    "TimePoint"
                };
                let E::Call(c) = value else {
                    return Err(format!("expected {name}(u64)"));
                };
                if !is_path(&c.func, name) {
                    return Err(format!("expected {name}"));
                }
                count(name, c.args.len(), 1)?;
                code.extend(self.expr(&c.args[0], Some(&Ty::U64))?.code);
                code.push(Step::Drop);
                None
            }
            ScValType::U128 | ScValType::I128 => {
                let (name, hi) = if tag == ScValType::I128 {
                    ("Int128Parts", Ty::I64)
                } else {
                    ("UInt128Parts", Ty::U64)
                };
                self.discard_fields(value, name, &[("hi", hi), ("lo", Ty::U64)], code)?;
                None
            }
            ScValType::I256 | ScValType::U256 => {
                let (name, high) = if tag == ScValType::I256 {
                    ("Int256Parts", Ty::I64)
                } else {
                    ("UInt256Parts", Ty::U64)
                };
                self.discard_fields(
                    value,
                    name,
                    &[
                        ("hi_hi", high),
                        ("hi_lo", Ty::U64),
                        ("lo_hi", Ty::U64),
                        ("lo_lo", Ty::U64),
                    ],
                    code,
                )?;
                None
            }
            ScValType::LedgerKeyNonce => {
                self.discard_fields(value, "ScNonceKey", &[("nonce", Ty::I64)], code)?;
                None
            }
            ScValType::Error => {
                let E::Call(c) = value else {
                    return Err("expected ScError".into());
                };
                self.scerror(c, code)?;
                None
            }
            _ => return Err("expected a scalar ScVal or a missing XDR container".into()),
        };
        if let Some(ty) = primitive {
            code.extend(self.expr(value, Some(&ty))?.code);
            code.push(Step::Drop);
        }
        Ok((tag, true))
    }
}
