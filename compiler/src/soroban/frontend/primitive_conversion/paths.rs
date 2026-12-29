//! Resolve associated/trait/UFCS spellings before evaluating the
//! argument. Ignore nonprimitive owners so their own implementations
//! (for example SDK collections or an inherent method) can dispatch.
use super::*;

pub(super) fn destination(hint: Option<&Ty>, fallible: bool, pointer: bool) -> Option<Scalar> {
    let t = if fallible {
        let Ty::LocalResult(ok, _) = hint? else {
            return None;
        };
        ok.as_ref()
    } else {
        hint?
    };
    Scalar::new(t, pointer)
}

impl Scope<'_> {
    pub(in super::super) fn pointer_annotation(&self, ty: &syn::Type) -> bool {
        self.defs.names.pointer_annotation(ty)
    }

    fn scalar_type(&self, t: &syn::Type) -> Option<Scalar> {
        let ty = self.defs.names.parse(t).ok()?;
        match ty.pointer_word() {
            Some(word) => Scalar::new(&word, true),
            None => Scalar::new(&ty, false),
        }
    }

    pub(super) fn conversion_request(
        &self,
        expr: &E,
        hint: Option<&Ty>,
        pointer: bool,
    ) -> Res<Option<Request>> {
        let E::Path(p) = expr else { return Ok(None) };
        let segments = &p.path.segments;
        let op = segments.last().unwrap();
        let method = op.ident.to_string();
        let (name, into, fallible) = match method.as_str() {
            "into" => ("Into", true, false),
            "from" => ("From", false, false),
            "try_into" => ("TryInto", true, true),
            "try_from" => ("TryFrom", false, true),
            _ => return Ok(None),
        };
        let mut owner = None;
        let mut argument = None;
        if let Some(q) = &p.qself {
            let Some(scalar) = self.scalar_type(&q.ty) else {
                return Ok(None);
            };
            owner = Some(scalar);
        }
        if segments.len() == 2 && segments[0].ident == name {
            match &segments[0].arguments {
                syn::PathArguments::None => {}
                syn::PathArguments::AngleBracketed(g) if g.args.len() == 1 => {
                    if let syn::GenericArgument::Type(t) = &g.args[0] {
                        if !matches!(t, syn::Type::Infer(_)) {
                            let Some(scalar) = self.scalar_type(t) else {
                                return Ok(None);
                            };
                            argument = Some(scalar);
                        }
                    } else {
                        return Err(format!("{name} expects a type"));
                    }
                }
                _ => return Err(format!("{name} takes one type argument")),
            }
        } else if segments.len() == 2 && owner.is_none() {
            let Some(scalar) = self.scalar_type(&conversions::owner(&p.path)) else {
                return Ok(None);
            };
            owner = Some(scalar);
        } else if segments.len() != 1 || owner.is_none() {
            return Ok(None);
        }
        if !op.arguments.is_none() {
            return Err(format!("place the type argument on {name}, not {method}"));
        }
        let (source, target) = if into {
            (owner, argument)
        } else {
            (argument, owner)
        };
        let Some(target) = target.or_else(|| destination(hint, fallible, pointer)) else {
            return Ok(None);
        };
        Ok(Some(Request {
            source,
            target,
            method,
            fallible,
        }))
    }

    // Track source distinctions for integer expressions without changing
    // their physical word or the public ABI. SDK lengths are u32, while
    // Rust lengths and iterator positions are usize.
    pub(in super::super) fn pointer_source(&self, e: &E) -> bool {
        match borrows::strip(e) {
            E::Cast(c) => self.defs.names.pointer_annotation(&c.ty),
            E::Lit(syn::ExprLit {
                lit: syn::Lit::Int(n),
                ..
            }) => {
                matches!(n.suffix(), "usize" | "isize")
            }
            E::Path(p) => {
                let parts = &p.path.segments;
                if parts.len() == 1 {
                    let name = parts[0].ident.to_string();
                    match self.names.get(&name) {
                        Some((slot, _)) => self.pointer_words.contains(slot),
                        None => self.defs.names.pointer_values.contains(&name),
                    }
                } else {
                    parts.len() == 2
                        && (parts[1].ident == "MAX" || parts[1].ident == "MIN")
                        && self
                            .defs
                            .names
                            .pointer_annotation(&conversions::owner(&p.path))
                }
            }
            E::Reference(r) => self.pointer_source(&r.expr),
            E::Unary(u) => self.pointer_source(&u.expr),
            E::Binary(b) => {
                self.pointer_source(&b.left)
                    || (expr::bare(&b.left) && self.pointer_source(&b.right))
            }
            E::Call(c) => {
                if let Ok(Some(req)) = self.conversion_request(&c.func, None, false) {
                    return req.target.pointer;
                }
                let E::Path(p) = &*c.func else { return false };
                let parts = &p.path.segments;
                if parts.len() == 1 {
                    self.defs
                        .names
                        .pointer_values
                        .contains(&parts[0].ident.to_string())
                } else {
                    parts.len() == 2
                        && self
                            .defs
                            .names
                            .pointer_annotation(&conversions::owner(&p.path))
                }
            }
            E::MethodCall(m) => match m.method.to_string().as_str() {
                "len" => match self.receiver_type(&m.receiver) {
                    Some(t) => !matches!(
                        t,
                        Ty::Bytes | Ty::BytesN(_) | Ty::String | Ty::Vec(_) | Ty::Map(..)
                    ),
                    None => !matches!(borrows::strip(&m.receiver), E::Call(c)
                        if matches!(&*c.func, E::Path(p)
                         if matches!(p.path.segments[0].ident.to_string().as_str(),
                            "Bytes" | "BytesN" | "Vec" | "Map" | "String"))),
                },
                "capacity" | "count" | "len_utf8" | "len_utf16" | "position" | "rposition" => true,
                "unwrap" | "expect" | "unwrap_or" | "unwrap_or_default" | "ok" | "get"
                | "clone" | "min" | "max" | "clamp" | "wrapping_add" | "wrapping_sub"
                | "checked_add" | "checked_sub" | "saturating_add" | "saturating_sub" => {
                    self.pointer_source(&m.receiver)
                }
                "parse" => m.turbofish.as_ref().is_some_and(|g| {
                    matches!(g.args.first(), Some(syn::GenericArgument::Type(t))
                        if self.defs.names.pointer_annotation(t))
                }),
                _ => false,
            },
            _ => false,
        }
    }
}

impl types::Names {
    // This also accepts Result<usize, _>, which cannot be parsed as a
    // fully concrete type before seeing its initializer.
    pub(in crate::soroban) fn pointer_annotation(&self, ty: &syn::Type) -> bool {
        let mut t = ty;
        // Use the same depth bound as Names::expand for malformed aliases.
        for _ in 0..48 {
            match t {
                syn::Type::Reference(r) => t = &r.elem,
                syn::Type::Path(p) if p.path.segments.len() == 1 => {
                    let part = &p.path.segments[0];
                    let name = part.ident.to_string();
                    match name.as_str() {
                        "usize" | "isize" | "NonZeroUsize" | "NonZeroIsize" => return true,
                        "Result" | "Option" | "NonZero" => {
                            let syn::PathArguments::AngleBracketed(g) = &part.arguments else {
                                break;
                            };
                            let Some(syn::GenericArgument::Type(inner)) = g.args.first() else {
                                break;
                            };
                            t = inner;
                        }
                        _ => {
                            let Some(alias) = self.aliases.get(&name) else {
                                break;
                            };
                            t = alias;
                        }
                    }
                }
                _ => break,
            }
        }
        false
    }
}
