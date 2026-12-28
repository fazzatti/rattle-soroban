//! Specialize local Rust helpers at their concrete call sites. Every
//! instance is checked and lowered like an ordinary private function.
use super::*;
mod associated;
mod codecs;
mod payload;
mod records;
mod sdk;
pub(super) use payload::Payload;
pub(super) use records::{arguments, Record, Sum};
use syn::{
    visit_mut::{self, VisitMut},
    GenericArgument as Arg, GenericParam as Param, Generics, Type,
};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Binding {
    Type(Ty),
    Number(u32),
}

#[derive(Default)]
pub(super) struct Parameters {
    // true denotes an integer constant (u32 or Wasm32 usize).
    order: Vec<String>,
    kinds: BTreeMap<String, bool>,
    values: BTreeMap<String, Binding>,
    bounds: BTreeMap<String, Vec<String>>,
    codecs: BTreeMap<String, BTreeMap<String, codecs::Codec>>,
    local: BTreeMap<String, Vec<String>>,
    associated: BTreeMap<(String, String, String), Type>,
}

fn simple(t: &Type) -> Option<String> {
    if let Type::Path(t) = t {
        return t.path.get_ident().map(ToString::to_string);
    }
    None
}

pub(super) fn plain(t: &Type) -> &Type {
    match t {
        Type::Reference(r) if r.mutability.is_none() => &r.elem,
        _ => t,
    }
}

impl Parameters {
    pub fn new(g: &Generics) -> Res<Self> {
        Self::parse(g, None)
    }

    pub fn in_scope(g: &Generics, names: &types::Names) -> Res<Self> {
        Self::parse(g, Some(names))
    }

    fn parse(g: &Generics, names: Option<&types::Names>) -> Res<Self> {
        let mut p = Self::default();
        for arg in &g.params {
            let (id, constant) = match arg {
                Param::Type(t) if t.default.is_none() && t.attrs.is_empty() => {
                    let name = t.ident.to_string();
                    for b in &t.bounds {
                        p.bound(&name, b, names)?;
                    }
                    (name, false)
                }
                Param::Const(n)
                    if n.default.is_none()
                        && n.attrs.is_empty()
                        && matches!(simple(&n.ty).as_deref(), Some("u32" | "usize")) =>
                {
                    (n.ident.to_string(), true)
                }
                _ => {
                    return Err(
                        "use type parameters or const parameters of type u32 or usize".into(),
                    )
                }
            };
            p.order.push(id.clone());
            if Ty::simple(&id).is_some()
                || id == "Env"
                || p.kinds.insert(id.clone(), constant).is_some()
            {
                return Err(format!("duplicate or reserved generic parameter {id}"));
            }
        }
        if let Some(clause) = &g.where_clause {
            // Storage::get puts V::Error before the bound that defines it.
            // Collect the direct obligations first, independent of their order.
            let mut projections = Vec::new();
            for predicate in &clause.predicates {
                if let syn::WherePredicate::Type(t) = predicate {
                    if let Some(name) = simple(&t.bounded_ty)
                        .filter(|name| p.kinds.get(name) == Some(&false) && t.lifetimes.is_none())
                    {
                        for b in &t.bounds {
                            p.bound(&name, b, names)?;
                        }
                        continue;
                    }
                    if let Type::Path(ty) = &t.bounded_ty {
                        if ty.path.segments.last().unwrap().ident == "Error" {
                            projections.push((ty, t));
                            continue;
                        }
                    }
                }
                return Err("where clauses must bound a declared type parameter".into());
            }
            for (ty, predicate) in projections {
                if !p.sdk_error_bounds(ty, predicate, names) {
                    return Err("where clauses on an associated error require a matching TryFromVal or TryIntoVal bound and an unambiguous T::Error with Debug or Into<soroban_sdk::Error>".into());
                }
            }
        }
        Ok(p)
    }

    // Both fallible SDK traits require Debug + Into<soroban_sdk::Error>.
    // An implied bound does not change the actual error type of the impl.
    fn sdk_error_bounds(
        &self,
        ty: &syn::TypePath,
        predicate: &syn::PredicateType,
        names: Option<&types::Names>,
    ) -> bool {
        use quote::ToTokens;
        let path = &ty.path;
        if predicate.lifetimes.is_some()
            || path.leading_colon.is_some()
            || path.segments.len() != 2
            || !path.segments[1].arguments.is_none()
            || predicate.bounds.is_empty()
        {
            return false;
        }
        let visible = |id: &str| {
            !self.kinds.contains_key(id) && !names.is_some_and(|n| n.local_traits.contains_key(id))
        };
        for bound in &predicate.bounds {
            let syn::TypeParamBound::Trait(mut t) = bound.clone() else {
                return false;
            };
            let params = std::mem::take(&mut t.path.segments.last_mut().unwrap().arguments);
            let id = t.to_token_stream().to_string().replace(' ', "");
            match id.as_str() {
                "core::fmt::Debug" if params.is_none() => continue,
                "Debug" if params.is_none() && visible("Debug") => continue,
                "core::convert::Into" => {}
                "Into" if visible("Into") => {}
                _ => return false,
            }
            let syn::PathArguments::AngleBracketed(g) = params else {
                return false;
            };
            let mut args = g.args.into_iter();
            let (Some(Arg::Type(target)), None) = (args.next(), args.next()) else {
                return false;
            };
            if simple(&target).is_some_and(|id| self.kinds.contains_key(&id))
                || names.is_none_or(|n| n.parse(&target) != Ok(Ty::Error))
            {
                return false;
            }
        }
        self.error_provider(ty)
    }

    fn bound(
        &mut self,
        name: &str,
        b: &syn::TypeParamBound,
        names: Option<&types::Names>,
    ) -> Res<()> {
        use quote::ToTokens;
        let bad = || format!("unsupported generic bound {}", b.to_token_stream());
        // Generic instances contain owned values. References in the
        // helper signature borrow those values for the call only.
        if matches!(b, syn::TypeParamBound::Lifetime(l) if l.ident == "static") {
            return Ok(());
        }
        let syn::TypeParamBound::Trait(t) = b else {
            return Err(bad());
        };
        let path = &t.path;
        let id = path.segments.last().unwrap().ident.to_string();
        let namespace = path
            .segments
            .iter()
            .take(path.segments.len() - 1)
            .map(|s| s.ident.to_string())
            .collect::<Vec<_>>()
            .join("::");
        if t.lifetimes.is_some() || !matches!(t.modifier, syn::TraitBoundModifier::None) {
            return Err(bad());
        }
        let params = path
            .segments
            .last()
            .unwrap()
            .arguments
            .to_token_stream()
            .to_string()
            .replace(' ', "");
        if (namespace.is_empty() && names.is_some_and(|n| n.local_traits.contains_key(&id)))
            || sdk::recognized(&namespace, &id)
        {
            self.associated_bounds(name, &id, &path.segments.last().unwrap().arguments)?;
            self.local.entry(name.to_owned()).or_default().push(id);
            return Ok(());
        }
        let (module, expected) = match id.as_str() {
            "Copy" | "Sized" => ("core::marker", String::new()),
            "Clone" => ("core::clone", String::new()),
            "Debug" => ("core::fmt", String::new()),
            "Ord" | "PartialOrd" | "Eq" | "PartialEq" => ("core::cmp", String::new()),
            "Default" => ("core::default", String::new()),
            "Add" | "Sub" | "Mul" | "Div" | "Rem" | "BitAnd" | "BitOr" | "BitXor" | "Neg"
            | "Not" => ("core::ops", format!("<Output={name}>")),
            "IntoVal" | "TryFromVal" | "FromVal" | "TryIntoVal" => {
                if !namespace.is_empty() && namespace != "soroban_sdk" {
                    return Err(bad());
                }
                return self
                    .codec(name, path.segments.last().unwrap())
                    .ok_or_else(bad);
            }
            "Borrow" if namespace.is_empty() || namespace == "core::borrow" => {
                return self
                    .codec(name, path.segments.last().unwrap())
                    .ok_or_else(bad)
            }
            "Topics" | "ConstructorArgs" => ("soroban_sdk", String::new()),
            "Union" if params == "<ScValType>" || params == "<ScErrorType>" => {
                ("soroban_sdk::xdr", params.clone())
            }
            "Enum" | "Name" | "ReadXdr" | "WriteXdr" => ("soroban_sdk::xdr", String::new()),
            _ => return Err(bad()),
        };
        if !namespace.is_empty() && namespace != module || params != expected {
            return Err(bad());
        }
        let bound = if id == "Union" {
            format!("Union{params}")
        } else {
            id
        };
        self.bounds.entry(name.to_owned()).or_default().push(bound);
        Ok(())
    }

    fn assign(&mut self, name: &str, value: Binding) -> Res<()> {
        // Bind reflection over the generated XDR name, just like ScVal.
        // Re-parsing the specialized signature restores its guest type.
        // A user declaration named ScError already has its own binding.
        let value = match value {
            Binding::Type(Ty::ScError) => Binding::Type(Ty::Named("ScError".into())),
            other => other,
        };
        // The SDK unwrap bounds take the Rust carrier itself, including
        // the success tag on Result<T, Infallible>. This is a private
        // helper parameter. It still cannot appear in the exported ABI.
        let unwrap = self.local.get(name).is_some_and(|bounds| {
            bounds
                .iter()
                .any(|id| matches!(id.as_str(), "UnwrapOptimized" | "UnwrapInfallible"))
        });
        // Names::parse and Ty::outcome already choose LocalResult for
        // conversion errors. Bind that carrier unchanged, including aliases.
        if let Binding::Type(t) = &value {
            // In fn accepted<E>(r: Result<u32, E>), E can be the SDK's
            // private error marker. Substitution does not encode E as a Val.
            // Keep the wire and storage checks on the resulting type.
            let marker = matches!(
                t,
                Ty::CodecError
                    | Ty::ConversionError(
                        types::ConversionKind::Sdk | types::ConversionKind::Infallible
                    )
            );
            if !marker && (!unwrap || !matches!(t, Ty::LocalResult(..) | Ty::LocalOption(_))) {
                t.general_value()?;
            }
            check_size(t, 0, &mut 1024)?;
        }
        if self.kinds.get(name) != Some(&matches!(value, Binding::Number(_))) {
            return Err(format!("wrong kind of generic argument for {name}"));
        }
        if let Some(old) = self.values.get(name) {
            if old != &value {
                return Err(format!(
                    "conflicting values for generic parameter {name}: {old:?} and {value:?}"
                ));
            }
        } else {
            self.values.insert(name.to_owned(), value);
        }
        Ok(())
    }

    pub fn explicit(
        &mut self,
        args: &syn::AngleBracketedGenericArguments,
        parse: impl FnMut(&Type) -> Res<Ty>,
    ) -> Res<()> {
        self.explicit_at(args, 0..self.order.len(), parse)
    }

    pub fn explicit_at(
        &mut self,
        args: &syn::AngleBracketedGenericArguments,
        range: std::ops::Range<usize>,
        mut parse: impl FnMut(&Type) -> Res<Ty>,
    ) -> Res<()> {
        if args.args.len() != range.len() {
            return Err(format!("expected {} generic arguments", range.len()));
        }
        for (i, arg) in range.zip(&args.args) {
            let id = self.order[i].clone();
            let value = match arg {
                Arg::Type(Type::Infer(_)) => continue,
                Arg::Type(t) => Binding::Type(parse(t)?),
                Arg::Const(n) => Binding::Number(types::unsigned(n)?),
                _ => return Err("expected a concrete type or unsigned constant".into()),
            };
            self.assign(&id, value)?;
        }
        Ok(())
    }

    // Infer through value tuples and SDK containers without evaluating
    // arguments again. The final concrete signature enforces the full shape.
    pub fn infer(&mut self, pat: &Type, actual: &Ty, names: &types::Names) -> Res<()> {
        let pat = plain(pat);
        if let Some(name) = simple(pat).filter(|s| self.kinds.contains_key(s)) {
            return self.assign(&name, Binding::Type(actual.clone()));
        }
        if let (Type::Array(a), Ty::Array(elem, n)) = (pat, actual) {
            self.infer(&a.elem, elem, names)?;
            if let syn::Expr::Path(p) = &a.len {
                if let Some(id) = p.path.get_ident() {
                    self.assign(&id.to_string(), Binding::Number(*n))?;
                }
            }
        }
        if let (Type::Tuple(t), Ty::Tuple(tys)) = (pat, actual) {
            for (p, t) in t.elems.iter().zip(tys) {
                self.infer(p, t, names)?;
            }
        }
        if let Type::Path(t) = pat {
            let seg = t.path.segments.last().unwrap();
            if let syn::PathArguments::AngleBracketed(g) = &seg.arguments {
                let args = g.args.iter().collect::<Vec<_>>();
                let name = seg.ident.to_string();
                let owner = names.identity_alias(&name).unwrap_or(name);
                match (owner.as_str(), args.as_slice(), actual) {
                    ("Wrapping", [Arg::Type(t)], Ty::Wrapping(v))
                    | ("Saturating", [Arg::Type(t)], Ty::Saturating(v)) => {
                        self.infer(t, v, names)?
                    }
                    (name, _, t) if t.data_name() == Some(name) && t.generic_args().is_some() => {
                        for (pattern, arg) in g.args.iter().zip(t.generic_args().unwrap()) {
                            if let Arg::Type(t) = pattern {
                                match arg {
                                    Binding::Type(v) => self.infer(t, v, names)?,
                                    Binding::Number(n) => {
                                        if let Some(param) = simple(t) {
                                            self.assign(&param, Binding::Number(*n))?;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ("Pin", [Arg::Type(t)], Ty::Pinned(v)) => {
                        self.infer(t, &Ty::Boxed(v.clone()), names)?
                    }
                    ("Box", [Arg::Type(t)], Ty::Boxed(v))
                    | ("Option", [Arg::Type(t)], Ty::Option(v) | Ty::LocalOption(v))
                    | ("VecDeque", [Arg::Type(t)], Ty::HeapDeque(v))
                    | ("LinkedList", [Arg::Type(t)], Ty::HeapList(v))
                    | ("BinaryHeap", [Arg::Type(t)], Ty::BinaryHeap(v))
                    | ("Vec", [Arg::Type(t)], Ty::Vec(v) | Ty::HeapVec(v)) => {
                        self.infer(t, v, names)?
                    }
                    ("Map", [Arg::Type(a), Arg::Type(b)], Ty::Map(k, v))
                    | (
                        "Result",
                        [Arg::Type(a), Arg::Type(b)],
                        Ty::Result(k, v) | Ty::LocalResult(k, v),
                    ) => {
                        self.infer(a, k, names)?;
                        self.infer(b, v, names)?;
                    }
                    ("BytesN", [Arg::Type(t)], Ty::BytesN(n)) => {
                        if let Some(id) = simple(t) {
                            self.assign(&id, Binding::Number(*n))?;
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    pub fn argument(&self, t: &Type, defs: &Defs) -> Option<Ty> {
        // A global record with the same spelling as a parameter must
        // not become a type hint while the parameter is still unknown.
        if !self.inferred() && self.unresolved(t) {
            return None;
        }
        let mut t = plain(t).clone();
        Substitution(&self.values, self.projections(&defs.names).ok()?).visit_type_mut(&mut t);
        let ty = defs.names.parse(&defs.resolve_sdk_type(&t).ok()?).ok()?;
        ty.valid(defs).ok()?;
        Some(ty)
    }

    pub fn inferred(&self) -> bool {
        self.values.len() == self.order.len()
    }

    pub fn complete(&self, defs: &Defs) -> Res<Vec<Binding>> {
        let mut key = Vec::new();
        for name in self.kinds.keys() {
            let b = self
                .values
                .get(name)
                .ok_or_else(|| format!("cannot infer {name}. Supply explicit generic arguments"))?;
            key.push(b.clone());
            if let Binding::Type(ty) = b {
                // The SDK's generated enum/union names may parameterize
                // static queries. Instance signatures still require ABI types.
                let raw = match ty {
                    Ty::Named(n)
                        if !defs.types.contains_key(n)
                            && matches!(
                                n.as_str(),
                                "ScVal" | "ScError" | "ScValType" | "ScErrorType" | "ScErrorCode"
                            ) =>
                    {
                        Some(n.as_str())
                    }
                    _ => {
                        ty.valid(defs)?;
                        None
                    }
                };
                // Check the obligation even if no method is called. Impl
                // headers may further restrict the record's parameters.
                for id in self.local.get(name).into_iter().flatten() {
                    sdk::check(ty, id, defs)?;
                }
                self.check_codecs(name, ty, defs)?;
                for bound in self.bounds.get(name).into_iter().flatten() {
                    let ok = match bound.as_str() {
                        "Union<ScValType>" => raw == Some("ScVal"),
                        "Union<ScErrorType>" => raw == Some("ScError"),
                        "Enum" => matches!(raw, Some("ScValType" | "ScErrorType" | "ScErrorCode")),
                        "Name" => raw.is_some(),
                        "Copy" => {
                            copyable(ty, defs)
                                || matches!(raw, Some("ScValType" | "ScErrorType" | "ScErrorCode"))
                        }
                        "Clone" | "Eq" | "Ord" | "PartialOrd" => marker_allows(ty, bound),
                        "ReadXdr" | "WriteXdr" if raw.is_some() => true,
                        "ReadXdr" | "WriteXdr" => xdr_marker(ty),
                        "Topics" | "ConstructorArgs" => defs.sdk_argument_bound(ty),
                        "Default" => defs.default_value(ty).is_ok(),
                        "Neg" => match ty {
                            Ty::Wrapping(_) => true,
                            Ty::Saturating(t) | Ty::NonZero(t) => t.integer().unwrap().1,
                            _ => ty.integer().is_some_and(|(_, signed)| signed),
                        },
                        "Not" => {
                            ty.integer().is_some()
                                || *ty == Ty::Bool
                                || ty.arithmetic_wrapper().is_some()
                        }
                        "BitOr" if matches!(ty, Ty::NonZero(_)) => true,
                        "Add" | "Sub" | "Mul" | "Div" | "Rem" | "BitAnd" | "BitOr" | "BitXor" => {
                            ty.integer().is_some() || ty.arithmetic_wrapper().is_some()
                        }
                        _ => true,
                    };
                    if !ok {
                        return Err(format!("{ty:?} does not implement {bound} for this helper"));
                    }
                }
            }
        }
        self.check_associated(defs)?;
        Ok(key)
    }

    fn substitution(&self) -> Substitution<'_> {
        Substitution(&self.values, parse::Projections::default())
    }

    pub fn instantiate(&self, body: &mut parse::Body, names: &types::Names) -> Res<()> {
        let mut subst = Substitution(&self.values, self.projections(names)?);
        body.sig.generics = Generics::default();
        subst.visit_signature_mut(&mut body.sig);
        for callback in body.callbacks.slots.values_mut() {
            subst.visit_parenthesized_generic_arguments_mut(&mut callback.signature);
        }
        subst.visit_block_mut(&mut body.block);
        Ok(())
    }
}

// On wasm32v1-none the generated raw XDR traits have no I/O methods.
// Keep their marker bounds separate from the SDK's ScVal serialization.
fn xdr_marker(t: &Ty) -> bool {
    match t {
        Ty::Option(inner) => xdr_marker(inner),
        t => matches!(
            t,
            Ty::Void | Ty::Bool | Ty::I32 | Ty::U32 | Ty::I64 | Ty::U64
        ),
    }
}

// SDK ConversionError derives Debug, PartialEq and Eq. The XDR codec
// error has Debug and PartialEq only. A derived implementation on a
// private container inherits each field's limitations.
pub(super) fn marker_allows(ty: &Ty, bound: &str) -> bool {
    let field = |t: &Ty| marker_allows(t, bound);
    match ty {
        Ty::ConversionError(types::ConversionKind::Sdk) => {
            !matches!(bound, "Clone" | "PartialOrd" | "Ord")
        }
        Ty::CodecError => !matches!(bound, "Clone" | "Eq" | "PartialOrd" | "Ord"),
        Ty::GenericRecord(record) => record.values().all(field),
        Ty::GenericEnum(sum) => sum.layout.values().all(field),
        Ty::Tuple(fields) => fields.iter().all(field),
        Ty::Array(t, _) | Ty::Option(t) | Ty::LocalOption(t) => field(t),
        Ty::Result(t, e) | Ty::LocalResult(t, e) => field(t) && field(e),
        _ => true,
    }
}

fn copyable(ty: &Ty, defs: &Defs) -> bool {
    match ty {
        Ty::NonZero(_) | Ty::Wrapping(_) | Ty::Saturating(_) | Ty::IntErrorKind | Ty::Char => true,
        Ty::Tuple(parts) => parts.iter().all(|t| copyable(t, defs)),
        Ty::Array(t, _) | Ty::Option(t) | Ty::LocalOption(t) => copyable(t, defs),
        Ty::Result(a, b) | Ty::LocalResult(a, b) => copyable(a, defs) && copyable(b, defs),
        Ty::Named(name) | Ty::LocalRecord(name) | Ty::LocalEnum(name) => defs.copies.contains(name),
        Ty::GenericRecord(record) => record.copyable(defs),
        Ty::GenericEnum(sum) => {
            defs.copies.contains(&sum.name)
                && sum
                    .layout
                    .cases
                    .values()
                    .flat_map(|v| &v.fields)
                    .all(|(_, field)| field.value().is_some_and(|t| copyable(t, defs)))
        }
        _ => matches!(
            ty,
            Ty::Void
                | Ty::Bool
                | Ty::Val
                | Ty::Error
                | Ty::ConversionError(types::ConversionKind::Infallible)
                | Ty::U8
                | Ty::I8
                | Ty::U16
                | Ty::I16
                | Ty::U32
                | Ty::I32
                | Ty::U64
                | Ty::I64
                | Ty::U128
                | Ty::I128
        ),
    }
}

struct Substitution<'a>(&'a BTreeMap<String, Binding>, parse::Projections);

impl VisitMut for Substitution<'_> {
    fn visit_type_mut(&mut self, t: &mut Type) {
        // A projected type belongs to its impl's scope. A second pass
        // would capture an identically named caller parameter.
        if self.1.project_type(t) {
            return;
        }
        if let Some(Binding::Type(ty)) = simple(t).and_then(|s| self.0.get(&s)) {
            *t = source_type(ty);
        } else {
            visit_mut::visit_type_mut(self, t);
        }
    }

    fn visit_generic_argument_mut(&mut self, arg: &mut Arg) {
        // In an angle-bracketed list, syn parses a bare N as a type.
        // Its declaration determines whether it is a const parameter.
        if let Arg::Type(t) = arg {
            if let Some(Binding::Number(n)) = simple(t).and_then(|s| self.0.get(&s)) {
                *arg = Arg::Const(syn::parse_quote!(#n));
                return;
            }
        }
        visit_mut::visit_generic_argument_mut(self, arg);
    }

    fn visit_expr_mut(&mut self, e: &mut syn::Expr) {
        if let syn::Expr::Path(p) = e {
            if self.1.project_expr(p) {
                return;
            }
            let first = &mut p.path.segments[0];
            match self.0.get(&first.ident.to_string()) {
                Some(Binding::Number(n)) => {
                    *e = syn::parse_quote!(#n);
                    return;
                }
                Some(Binding::Type(ty)) => {
                    if let Type::Path(replacement) = source_type(ty) {
                        *first = replacement.path.segments.last().unwrap().clone();
                    }
                }
                _ => {}
            }
        }
        visit_mut::visit_expr_mut(self, e);
    }

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        use quote::ToTokens;
        if let Ok(mut args) = m.parse_body_with(
            syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated,
        ) {
            for e in &mut args {
                self.visit_expr_mut(e);
            }
            m.tokens = args.into_token_stream();
        }
    }
}

pub(super) fn source_type(ty: &Ty) -> Type {
    match ty {
        Ty::Error => syn::parse_quote!(soroban_sdk::Error),
        Ty::CodecError => syn::parse_quote!(xdr::Error),
        Ty::ScError => syn::parse_quote!(ScError),
        Ty::ConversionError(types::ConversionKind::Sdk) => syn::parse_quote!(ConversionError),
        Ty::ConversionError(types::ConversionKind::Infallible) => syn::parse_quote!(Infallible),
        Ty::Option(t) | Ty::LocalOption(t) => {
            let t = source_type(t);
            syn::parse_quote!(Option<#t>)
        }
        Ty::Vec(t) => {
            let t = source_type(t);
            syn::parse_quote!(Vec<#t>)
        }
        Ty::Map(k, v) => {
            let (k, v) = (source_type(k), source_type(v));
            syn::parse_quote!(Map<#k,#v>)
        }
        Ty::Result(k, v) | Ty::LocalResult(k, v) => {
            let (k, v) = (source_type(k), source_type(v));
            syn::parse_quote!(Result<#k,#v>)
        }
        Ty::Tuple(ts) => {
            let parts = ts.iter().map(source_type);
            syn::parse_quote!((#(#parts,)*))
        }
        _ => syn::parse_str(&analysis::spelling(ty)).expect("closed source type"),
    }
}

// Polymorphic recursion can grow a tuple or a nested vector on every
// specialization. Bound the shape before cloning it into new source trees.
fn check_size(t: &Ty, depth: usize, budget: &mut usize) -> Res<()> {
    if depth > 32 || *budget == 0 {
        return Err("excessively large generic argument".into());
    }
    *budget -= 1;
    let mut check = |x: &Ty| check_size(x, depth + 1, budget);
    match t {
        Ty::Tuple(ts) => ts.iter().try_for_each(check),
        Ty::GenericEnum(sum) => {
            for arg in &sum.args {
                if let Binding::Type(t) = arg {
                    check(t)?;
                }
            }
            sum.layout.values().try_for_each(check)
        }
        Ty::GenericRecord(record) => {
            for arg in &record.args {
                if let Binding::Type(t) = arg {
                    check(t)?;
                }
            }
            record.values().try_for_each(check)
        }
        Ty::Array(t, _)
        | Ty::Boxed(t)
        | Ty::Pinned(t)
        | Ty::HeapVec(t)
        | Ty::HeapDeque(t)
        | Ty::HeapList(t)
        | Ty::BinaryHeap(t)
        | Ty::HeapSet(t)
        | Ty::Vec(t)
        | Ty::Option(t)
        | Ty::LocalOption(t) => check(t),
        Ty::Map(k, v) | Ty::HeapMap(k, v) | Ty::Result(k, v) | Ty::LocalResult(k, v) => {
            check(k)?;
            check(v)
        }
        _ => Ok(()),
    }
}

impl types::Names {
    // Only transparent aliases with all parameters in declaration order
    // can provide the owner's positions for inferred constructor arguments.
    pub fn identity_alias(&self, name: &str) -> Option<String> {
        use quote::ToTokens;
        let mut item = self.parameterized.get(name)?;
        for _ in 0..48 {
            let Type::Path(path) = item.ty.as_ref() else {
                return None;
            };
            let (_, args, _) = item.generics.split_for_impl();
            let segment = path.path.segments.first()?;
            if path.path.segments.len() != 1
                || args.to_token_stream().to_string()
                    != segment.arguments.to_token_stream().to_string()
            {
                return None;
            }
            let owner = segment.ident.to_string();
            let Some(next) = self.parameterized.get(&owner) else {
                return Some(owner);
            };
            item = next;
        }
        None
    }
}

pub(super) fn validate_alias(alias: &syn::ItemType) -> Res<()> {
    let p = Parameters::new(&alias.generics)?;
    if !p.bounds.is_empty() || !p.codecs.is_empty() {
        return Err("declare bounds on functions, not on type aliases".into());
    }
    Ok(())
}

pub(super) fn alias(
    declaration: &syn::ItemType,
    args: &syn::AngleBracketedGenericArguments,
    parse: impl FnMut(&Type) -> Res<Ty>,
) -> Res<Type> {
    let mut p = Parameters::new(&declaration.generics)?;
    p.explicit(args, parse)?;
    if p.values.len() != p.kinds.len() {
        return Err("supply all concrete arguments to a type alias".into());
    }
    let mut t = *declaration.ty.clone();
    p.substitution().visit_type_mut(&mut t);
    Ok(t)
}

// Borrowed helper inputs remain local immutable values. Do not erase
// lifetimes on return types, mutable inputs, or across an export boundary.
pub(super) fn lifetimes(sig: &mut syn::Signature) -> Res<()> {
    let mut names = BTreeSet::new();
    for l in sig.generics.lifetimes() {
        let id = l.lifetime.ident.to_string();
        if !l.bounds.is_empty()
            || !l.attrs.is_empty()
            || matches!(id.as_str(), "static" | "_")
            || !names.insert(id)
        {
            return Err("expected distinct unbounded input lifetimes".into());
        }
    }
    for arg in &mut sig.inputs {
        if let syn::FnArg::Typed(arg) = arg {
            if let Type::Reference(r) = &mut *arg.ty {
                // Static str is required by UnwrapOptimized::expect_optimized.
                // Retain this lifetime for the private signature's call check.
                if r.lifetime.as_ref().is_some_and(|l| l.ident == "static")
                    && matches!(&*r.elem, Type::Path(p) if p.path.is_ident("str"))
                {
                    continue;
                }
                if let Some(l) = r.lifetime.take() {
                    if l.ident != "_" && !names.contains(&l.ident.to_string()) {
                        return Err("borrowed helper uses an undeclared lifetime".into());
                    }
                }
            }
        }
    }
    sig.generics.params = std::mem::take(&mut sig.generics.params)
        .into_iter()
        .filter(|p| !matches!(p, Param::Lifetime(_)))
        .collect();
    Ok(())
}
