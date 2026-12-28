//! Fully qualified SDK trait calls carry a source type, a destination
//! and an environment. Validate these before reusing the usual adapter.
use super::*;
use syn::{GenericArgument, PathArguments, Type};

fn explicit(t: &&Type) -> bool {
    !matches!(t, Type::Infer(_))
}

impl Scope<'_> {
    pub(super) fn qualified_conversion(
        &mut self,
        call: &syn::ExprCall,
        path: &syn::ExprPath,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let parts = &path.path.segments;
        if parts.len() != 2 || (path.qself.is_none() && parts[0].arguments.is_none()) {
            return Ok(None);
        }
        let (op, from, fallible) = match parts[0].ident.to_string().as_str() {
            "TryFromVal" => ("try_from_val", true, true),
            "FromVal" => ("from_val", true, false),
            "TryIntoVal" => ("try_into_val", false, true),
            "IntoVal" => ("into_val", false, false),
            _ => return Ok(None),
        };
        if parts[1].ident != op || !parts[1].arguments.is_none() {
            return Err(format!(
                "use {}::{op} with type arguments on the trait",
                parts[0].ident
            ));
        }
        let PathArguments::AngleBracketed(g) = &parts[0].arguments else {
            return Err("qualify the SDK conversion trait with <Env, T>".into());
        };
        let mut args = g.args.iter();
        let (Some(GenericArgument::Type(env)), Some(GenericArgument::Type(item)), None) =
            (args.next(), args.next(), args.next())
        else {
            return Err("the SDK conversion trait needs two type arguments <Env, T>".into());
        };
        if !matches!(env, Type::Infer(_)) && !matches!(env, Type::Path(p) if p.path.is_ident("Env"))
        {
            return Err("the first SDK conversion parameter must be Env".into());
        }
        count(op, call.args.len(), 2)?;
        self.require_env(call.args.get(usize::from(!from)))?;
        let argument = &call.args[usize::from(from)];
        let owner = path.qself.as_ref().map(|q| q.ty.as_ref());
        let (source, target) = if from {
            (Some(item), owner)
        } else {
            (owner, Some(item))
        };
        let target = match target.filter(explicit) {
            Some(t) => {
                let target = self.defs.names.parse(t)?;
                let expected = if fallible {
                    hint.and_then(outcomes::parts).map(|(ok, _)| ok)
                } else {
                    hint
                };
                if let Some(want) = expected {
                    if want.clone().local(self.defs) != target.clone().local(self.defs) {
                        return Err(format!(
                            "qualified conversion returns {target:?}, expected {want:?}"
                        ));
                    }
                }
                target
            }
            None => result_target(hint, fallible)?,
        };
        let source = source.filter(explicit);
        let raw = self.qualified_input(argument, source)?;
        // The SDK's Vec<Val> -> Vec<T> implementation takes &Vec<Val>
        // as the trait parameter, while Vec<T> -> Vec<Val> takes Vec<T>.
        let borrowed = matches!(source, Some(Type::Reference(_)));
        if let (Ty::Vec(a), Ty::Vec(b)) = (&raw.ty, &target) {
            if **a == Ty::Val && **b != Ty::Val && self.reference_depth(argument) < 2 {
                return Err("use &Vec<Val> as the SDK source type and pass &&words".into());
            }
        }
        let shared_impl = match (&raw.ty, &target) {
            (Ty::Text(_) | Ty::Slice(..), _) => true,
            (Ty::Vec(a), Ty::Vec(_)) => **a == Ty::Val,
            (_, Ty::Val) => shared_val(&raw.ty),
            _ => false,
        };
        // Hash implements IntoVal on the owned type. The method borrows
        // self, but there is no independent implementation on &Hash.
        if borrowed && (self.is_digest(&raw) || !shared_impl) {
            return Err("the SDK has no conversion from this reference type. Pass the value by shared borrow".into());
        }
        if matches!((&raw.ty, &target), (Ty::Bytes, Ty::BytesN(_))) {
            return Err("use BytesN::try_from for Bytes or decode the byte object's Val".into());
        }
        self.sdk_trait_value(op, raw, target).map(Some)
    }

    pub(super) fn qualified_input(&mut self, argument: &E, source: Option<&Type>) -> Res<Expr> {
        let mut inner = borrows::strip(argument);
        while let E::Reference(r) = inner {
            inner = borrows::strip(&r.expr);
        }
        let literal = matches!(
            inner,
            E::Lit(syn::ExprLit {
                lit: syn::Lit::ByteStr(_),
                ..
            })
        );
        let view = matches!(inner, E::MethodCall(m) if matches!(m.method.to_string().as_str(),
            "as_val" | "as_bytes" | "as_ref" | "borrow"));
        let depth = self.reference_depth(argument) + usize::from(view || literal);
        if depth == 0 {
            return Err("borrow the source argument of a qualified SDK conversion".into());
        }
        if self.pointer_source(argument) {
            return Err("use a fixed-width SDK integer instead of usize or isize".into());
        }
        let Some(source) = source else {
            return self.expr(argument, None);
        };
        let (ty, borrowed) = match source {
            Type::Reference(r) if r.mutability.is_none() => (&*r.elem, true),
            ty => (ty, false),
        };
        let digest = parse::digest_annotation(ty, &self.defs.names);
        let expected = match ty {
            _ if digest => Ty::BytesN(32),
            Type::Path(p) if borrowed && p.path.is_ident("str") => Ty::Text(u32::MAX),
            Type::Slice(s) if borrowed => {
                Ty::Slice(Box::new(self.defs.names.parse(&s.elem)?), u32::MAX)
            }
            _ => storage::option_source(ty, &self.defs.names)?.local(self.defs),
        };
        if matches!(&expected, Ty::Option(t) if storage::borrowed(t))
            && depth == 1 + usize::from(borrowed)
            && !self.pointer_annotation(ty)
        {
            return self.sdk_value_input(argument, Some(&expected));
        }
        // Give unsuffixed literals and aggregate constructors their type
        // context. A hint of Val would erase the tag of an unrelated source.
        let infer = match &expected {
            Ty::Array(..) => matches!(inner, E::Array(_) | E::Repeat(_)),
            Ty::Tuple(_) => matches!(inner, E::Tuple(_)),
            Ty::Option(_) | Ty::LocalOption(_) | Ty::Result(..) | Ty::LocalResult(..) => true,
            _ => expr::bare(inner) && expected.integer().is_some(),
        };
        let hint = infer.then_some(&expected);
        let mut raw = self.expr(argument, hint)?;
        if digest != self.is_digest(&raw) {
            return Err(
                "qualified conversion requires the declared Hash<32> or BytesN<32> source".into(),
            );
        }
        // A byte string is an &[u8; N] in Rust. The frontend stores its
        // bytes in the same object as BytesN but the trait owners differ.
        if literal {
            if let Ty::BytesN(n) = raw.ty {
                raw = raw.array_view(Ty::Array(Box::new(Ty::U8), n));
            }
        }
        // A string literal or a named slice already denotes a reference.
        // Indexing a sequence with a range produces the unsized place.
        let range = matches!(inner, E::Index(i) if matches!(&*i.index, E::Range(_)));
        let matches = match (&expected, &raw.ty) {
            (Ty::Text(_), Ty::Text(_)) => !range || depth >= 2,
            (Ty::Slice(a, _), Ty::Slice(b, _)) => a == b && (!range || depth >= 2),
            _ => expected == raw.ty && depth == 1 + usize::from(borrowed),
        };
        if !matches || self.pointer_annotation(ty) {
            return Err(format!(
                "qualified SDK conversion expects a borrowed {}{expected:?} source, got {:?}",
                if borrowed { "&" } else { "" },
                raw.ty
            ));
        }
        Ok(raw)
    }
}

pub(super) fn shared_val(ty: &Ty) -> bool {
    !matches!(ty, Ty::Array(..) | Ty::Result(..) | Ty::LocalResult(..))
}
