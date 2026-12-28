//! Resolve concrete associated types before choosing a local Result carrier.
//! A projection is evidence of an impl, never permission to construct a
//! payload or coerce two different errors with the same representation.
use super::*;
use syn::visit_mut::{self, VisitMut};
use syn::{GenericArgument, PathArguments, Type};

mod declarations;

const FROM: &str = "try_from_val";
const INTO: &str = "try_into_val";
const NEVER: Ty = Ty::ConversionError(types::ConversionKind::Infallible);

pub(in crate::soroban::frontend) fn normalize(input: &Type, defs: &Defs) -> Res<Option<Type>> {
    if !declarations::needed(input, &defs.names) {
        return Ok(None);
    }
    let mut ty = input.clone();
    let mut resolver = Resolver {
        defs,
        error: None,
        stack: vec![],
        remaining: 4096,
    };
    resolver.visit_type_mut(&mut ty);
    if let Some(e) = resolver.error {
        return Err(e);
    }
    Ok(Some(ty))
}

struct Resolver<'a> {
    defs: &'a Defs,
    error: Option<String>,
    stack: Vec<String>,
    remaining: usize,
}

impl VisitMut for Resolver<'_> {
    fn visit_type_mut(&mut self, ty: &mut Type) {
        // Inner Error projections determine whether the outer Result has
        // an UnwrapInfallible impl. Keep the ordinary type parser in charge
        // of the surrounding Option/Result/tuple layout and validation.
        visit_mut::visit_type_mut(self, ty);
        if self.error.is_none() {
            if let Err(e) = self.resolve(ty) {
                self.error = Some(e);
            }
        }
    }
}

fn projection(t: &Type, defs: &Defs) -> Res<Option<Type>> {
    let Type::Path(syn::TypePath {
        qself: Some(q),
        path,
    }) = t
    else {
        return Ok(None);
    };
    let parts = &path.segments;
    if q.as_token.is_none() || parts.len() != 2 {
        return Ok(None);
    }
    let name = parts[0].ident.to_string();
    let member = parts[1].ident.to_string();
    let trait_name = name.as_str();
    let names = &defs.names;
    if defs.types.contains_key(&name)
        || (names.local_traits.contains_key(&name) && !names.sdk_extensions.contains(&name))
    {
        return Ok(None);
    }
    if matches!(
        (trait_name, member.as_str()),
        ("GenRange", "RangeBound") | ("GenLen", "Len") | ("ToShuffled", "Shuffled")
    ) && parts.iter().all(|s| s.arguments.is_none())
    {
        let receiver = names.parse(&q.ty)?;
        let mut items =
            generic::Parameters::implementation_types(&receiver, trait_name, names, Some(defs))?;
        return Ok(items.remove(&member));
    }
    let unwrap = matches!(trait_name, "UnwrapOptimized" | "UnwrapInfallible");
    let xdr = trait_name == "FromXdr";
    if !unwrap
        && !xdr
        && !matches!(
            trait_name,
            "TryFromVal"
                | "TryIntoVal"
                | "TryFromValForContractFn"
                | "TryFromValForCheckAuthPayload"
        )
    {
        return Ok(None);
    }
    let expected = if unwrap { "Output" } else { "Error" };
    if member != expected || !parts[1].arguments.is_none() {
        return Err(format!(
            "expected the SDK associated type {name}::{expected}"
        ));
    }
    let args = &parts[0].arguments;
    let owner = &*q.ty;
    let missing = || format!("no SDK implementation for {}", quote::quote!(#t));
    let err = if xdr || unwrap {
        if !args.is_none() {
            return Err(format!("the SDK trait {name} takes no type arguments"));
        }
        let receiver = names.parse(owner)?;
        if receiver
            .data_name()
            .is_some_and(|id| names.sdk_implementation(&name, id))
        {
            return generic::Parameters::implementation_types(&receiver, &name, names, Some(defs))?
                .remove(&member)
                .map(Some)
                .ok_or_else(missing);
        }
        if unwrap {
            let item = output(owner, names).ok_or_else(missing)?;
            let (_, error) = outcomes::parts(&receiver).ok_or_else(missing)?;
            if trait_name == "UnwrapInfallible" && error != Some(&NEVER) {
                return Err("UnwrapInfallible::Output requires Result<T, Infallible>".into());
            }
            if let Some(error) = error {
                error.clone().local(defs).valid(defs)?;
            }
            return Ok(Some(item));
        }
        receiver.clone().local(defs).valid(defs)?;
        conversion(&Ty::Val, &receiver, FROM, false, defs)
    } else {
        let PathArguments::AngleBracketed(g) = args else {
            return Err(format!("qualify {name} with <Env, T>"));
        };
        let mut args = g.args.iter();
        let (
            Some(GenericArgument::Type(Type::Path(env))),
            Some(GenericArgument::Type(other)),
            None,
        ) = (args.next(), args.next(), args.next())
        else {
            return Err(format!("qualify {name} with <Env, T>"));
        };
        if env.qself.is_some() || !env.path.is_ident("Env") {
            return Err(format!("the first parameter of {name} must be Env"));
        }
        let into = trait_name == "TryIntoVal";
        let (from, to) = if into { (owner, other) } else { (other, owner) };
        let (from, borrowed) = input(from, names)?;
        // This special impl belongs only to the signature payload trait.
        // Its Error projection conveys no Hash value or provenance.
        if trait_name == "TryFromValForCheckAuthPayload"
            && !borrowed
            && from == Ty::Val
            && hash(to, names)
        {
            Some(CONVERSION_ERROR)
        } else {
            let to = names.parse(to)?;
            from.clone().local(defs).valid(defs)?;
            to.clone().local(defs).valid(defs)?;
            conversion(&from, &to, if into { INTO } else { FROM }, borrowed, defs)
        }
    }
    .ok_or_else(missing)?;
    let syntax = generic::source_type(&err);
    (names.parse(&syntax)? == err)
        .then_some(Some(syntax))
        .ok_or_else(missing)
}

// Keep source syntax for the Ok type, including a nested Result's exact
// errors, rather than serializing its private register representation.
fn output(owner: &Type, names: &types::Names) -> Option<Type> {
    // Names::parse has already checked this chain for cycles and size.
    let mut ty = owner.clone();
    for _ in 0..48 {
        if let Type::Path(path) = &ty {
            if let Some(alias) = path
                .path
                .get_ident()
                .and_then(|id| names.aliases.get(&id.to_string()))
            {
                ty = alias.clone();
                continue;
            }
            let segment = path.path.segments.last()?;
            if let PathArguments::AngleBracketed(g) = &segment.arguments {
                if let Some(alias) = names.parameterized.get(&segment.ident.to_string()) {
                    ty = generic::alias(alias, g, |t| names.parse(t)).ok()?;
                    continue;
                }
                if let Some(GenericArgument::Type(ok)) = g.args.first() {
                    return Some(ok.clone());
                }
            }
        }
        break;
    }
    None
}

fn hash(t: &Type, names: &types::Names) -> bool {
    names.owner_generics("Hash").is_none()
        && !names.parameterized.contains_key("Hash")
        && (parse::digest_annotation(t, names)
            || matches!(t, Type::Path(p) if p.qself.is_none() && p.path.segments.len() == 1
        && p.path.segments[0].ident == "Hash"
        && matches!(&p.path.segments[0].arguments, PathArguments::AngleBracketed(g) if g.args.len() == 1
            && matches!(&g.args[0], GenericArgument::Const(n) if types::unsigned(n).is_ok()))))
}

fn input(t: &Type, names: &types::Names) -> Res<(Ty, bool)> {
    if let Type::Reference(r) = t {
        if r.mutability.is_some() || matches!(&*r.elem, Type::Reference(_)) {
            return Err("expected a shared SDK conversion input".into());
        }
        if matches!(&*r.elem, Type::Slice(_))
            || matches!(&*r.elem, Type::Path(p) if p.path.is_ident("str"))
        {
            return Ok((storage::input_annotation(t, names, 0)?, false));
        }
        return Ok((storage::input_annotation(&r.elem, names, 0)?, true));
    }
    Ok((storage::input_annotation(t, names, 0)?, false))
}

// The registered selector includes the TryIntoVal blanket impl derived
// from TryFromVal. An independent TryIntoVal never implies TryFromVal.
fn conversion(from: &Ty, to: &Ty, selector: &str, borrowed: bool, defs: &Defs) -> Option<Ty> {
    if !borrowed {
        if let Some(error) = defs.conversion_error(from, to, selector) {
            return Some(error);
        }
    }
    if let (Ty::Vec(a), Ty::Vec(b)) = (from, to) {
        return (if borrowed {
            **a == Ty::Val
        } else {
            **b == Ty::Val
        })
        .then_some(NEVER);
    }
    if borrowed && (*to != Ty::Val || !qualified::shared_val(from)) {
        return None;
    }
    if *to == Ty::Val {
        return val_error(from, true, defs);
    }
    if *from == Ty::Val {
        return val_error(to, false, defs);
    }
    match (from, to) {
        (a, b) if a == b && identity(a) => Some(CONVERSION_ERROR),
        (Ty::Text(_), Ty::Bytes | Ty::String | Ty::Symbol) | (Ty::BytesN(_), Ty::Bytes) => {
            Some(CONVERSION_ERROR)
        }
        (Ty::Array(t, _) | Ty::Slice(t, _), Ty::Bytes) if **t == Ty::U8 => Some(CONVERSION_ERROR),
        (Ty::BytesN(n), Ty::Array(t, m)) | (Ty::Array(t, m), Ty::BytesN(n))
            if **t == Ty::U8 && n == m =>
        {
            Some(CONVERSION_ERROR)
        }
        (Ty::Array(t, 0), Ty::Void) | (Ty::Void, Ty::Array(t, 0)) if **t == Ty::Val => {
            Some(Ty::Error)
        }
        (Ty::Array(t, _), Ty::Tuple(_)) if **t == Ty::Val => val_error(to, false, defs),
        (Ty::Tuple(fields), Ty::Array(t, _)) if **t == Ty::Val => fields
            .iter()
            .all(|f| conversion(f, &Ty::Val, FROM, false, defs).is_some())
            .then_some(Ty::Error),
        (Ty::Void, Ty::Vec(t)) if **t == Ty::Val => Some(CONVERSION_ERROR),
        (Ty::Tuple(fields), Ty::Vec(t)) if **t == Ty::Val => fields
            .iter()
            .all(|f| defs.val_encoder(f) || conversion(f, &Ty::Val, FROM, false, defs).is_some())
            .then_some(CONVERSION_ERROR),
        _ => None,
    }
}

impl Defs {
    // The blanket FromVal delegates to TryFromVal, and IntoVal to
    // FromVal. A standalone TryIntoVal proves neither implication.
    // Consult the registered implementation before the built-in table.
    pub(in crate::soroban) fn sdk_target_bound(
        &self,
        ty: &Ty,
        bound: &str,
        other: &Type,
    ) -> Res<bool> {
        if bound == "Borrow" {
            return Ok(self.borrowable(ty, &self.names.parse(other)?));
        }
        let (selector, encode) = match bound {
            "TryFromVal" => (FROM, false),
            "TryIntoVal" => (INTO, true),
            "FromVal" => ("from_val", false),
            _ => ("into_val", true),
        };
        let (endpoint, borrowed) = if encode {
            (self.names.parse(other)?, false)
        } else {
            input(other, &self.names)?
        };
        endpoint.clone().local(self).valid(self)?;
        if !borrowed && endpoint == Ty::Val {
            return Ok(self.sdk_val_bound(ty, bound));
        }
        let (from, to) = if encode {
            (ty, &endpoint)
        } else {
            (&endpoint, ty)
        };
        if !borrowed && self.conversion(from, to, selector).is_some() {
            return Ok(true);
        }
        // Byte-backed SDK wrappers implement IntoVal directly, without
        // the corresponding FromVal, TryFromVal or TryIntoVal.
        if let ("into_val", Ty::Curve(kind), Ty::BytesN(_)) = (selector, from, to) {
            return Ok(kind.wire() == *to);
        }
        let blanket = if selector == INTO { INTO } else { FROM };
        Ok(conversion(from, to, blanket, borrowed, self).is_some())
    }

    // Check the requested selector, including blanket impls registered
    // from TryFromVal. A standalone TryIntoVal does not imply IntoVal.
    // A bound need not materialize the implementation's associated Error.
    pub(in crate::soroban) fn sdk_val_bound(&self, ty: &Ty, bound: &str) -> bool {
        let (selector, encode) = match bound {
            "TryFromVal" => (FROM, false),
            "TryIntoVal" => (INTO, true),
            "FromVal" => ("from_val", false),
            // Parameters::complete dispatches exactly the four Val bounds.
            _ => ("into_val", true),
        };
        let (from, to) = if encode {
            (ty, &Ty::Val)
        } else {
            (&Ty::Val, ty)
        };
        self.conversion(from, to, selector).is_some() || self.builtin_val(ty, encode)
    }

    pub(in crate::soroban) fn sdk_argument_bound(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Void | Ty::Vec(_) => true,
            Ty::Tuple(fields) => fields.iter().all(|t| self.sdk_val_bound(t, "IntoVal")),
            _ => false,
        }
    }

    fn builtin_val(&self, ty: &Ty, encode: bool) -> bool {
        let field =
            |t: &Ty| self.sdk_val_bound(t, if encode { "TryIntoVal" } else { "TryFromVal" });
        match ty {
            Ty::Option(t) | Ty::LocalOption(t) => field(t),
            // Result's encoder requires Val: TryFromVal<Env, T>, a stronger
            // condition than the TryIntoVal required for tuple members.
            Ty::Result(t, e) => {
                e.contract_error(self)
                    && if encode {
                        self.conversion(t, &Ty::Val, FROM).is_some() || self.builtin_val(t, true)
                    } else {
                        field(t)
                    }
            }
            Ty::Tuple(fields) => fields.iter().all(field),
            Ty::Map(..) => self.collection_safe(ty).is_ok(),
            Ty::Vec(_) => encode || self.collection_safe(ty).is_ok(),
            Ty::Text(_) | Ty::Slice(..) => encode,
            Ty::Named(id) => self.types.contains_key(id),
            Ty::Void
            | Ty::Bool
            | Ty::Val
            | Ty::Error
            | Ty::U32
            | Ty::I32
            | Ty::U256
            | Ty::I256
            | Ty::Address
            | Ty::MuxedAddress
            | Ty::Symbol
            | Ty::String
            | Ty::Bytes
            | Ty::BytesN(_)
            | Ty::Timepoint
            | Ty::Duration
            | Ty::Curve(_)
            | Ty::U64
            | Ty::I64
            | Ty::U128
            | Ty::I128 => true,
            t => t.fixed_bytes().is_some(),
        }
    }
}

// SDK 30.1 forwards Option's associated error. Tuples and Result instead
// reclassify field failures as SDK Error. Collection retyping has its
// own bounds and does not eagerly decode elements.
fn val_error(ty: &Ty, encode: bool, defs: &Defs) -> Option<Ty> {
    match ty {
        Ty::Option(t) | Ty::LocalOption(t) => {
            if encode {
                conversion(t, &Ty::Val, INTO, false, defs)
            } else {
                conversion(&Ty::Val, t, FROM, false, defs)
            }
        }
        _ if !defs.builtin_val(ty, encode) => None,
        Ty::Map(..) if encode => Some(NEVER),
        Ty::Text(_) | Ty::Slice(..) => Some(Ty::Error),
        _ if sdk_error(ty) => Some(Ty::Error),
        _ => Some(CONVERSION_ERROR),
    }
}
