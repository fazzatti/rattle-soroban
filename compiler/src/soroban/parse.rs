//! Parse Rattle's Rust dialect with Soroban declarations and inline clauses.
//! syn handles ordinary Rust expressions. Only the syntax accepted by the
//! type checker has a lowering. Local macro_rules! use a bounded token
//! expander. No procedural macros, FFI or build scripts are executed.
mod authorization;
pub(super) mod callables;
mod client_names;
mod conditions;
mod contract;
mod crate_name;
pub(super) mod enums;
mod event;
mod macros;
mod modules;
pub(super) mod receivers;
mod services;
mod solidity;
mod specs;
mod traits;
pub(super) use conditions::Group;
pub(super) use contract::conversions::Template as ConversionTemplate;
pub(super) use contract::sdk_service;
pub(super) use traits::associated::Projections;
pub(super) type Clause = (Ident, Vec<syn::Expr>);
use super::*;
use syn::{
    braced,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    spanned::Spanned,
    Attribute, Ident, Token, Visibility,
};

pub struct File(Vec<Item>, schema::Origins);
enum Item {
    Function(Box<Body>),
    Conversion(Box<contract::conversions::Declaration>),
    Conditions(conditions::Declaration),
    Invariant(Clause),
    Impl(String, Option<Box<traits::Local>>),
    Static(String, String, syn::Type),
    SpecOwner(String),
    Struct(syn::ItemStruct),
    Enum(syn::ItemEnum),
    Trait(syn::ItemTrait, BTreeSet<String>),
    Service(services::Declaration),
    Constant(Option<String>, syn::ItemConst),
    Alias(syn::ItemType),
    Metadata(syn::ItemMacro),
    Solidity(String, Fields),
}

#[derive(Clone)]
pub struct Body {
    pub doc: stellar_xdr::StringM<1024>,
    pub sig: syn::Signature,
    client_result: bool,
    pub(in crate::soroban) callbacks: callables::Layout,
    pub(super) handles: BTreeMap<usize, (String, SdkParameter)>,
    pub public: bool,
    pub associated: Option<String>,
    pub inherent: bool,
    pub trait_name: Option<String>,
    pub owner_args: Option<Box<syn::AngleBracketedGenericArguments>>,
    pub custom_auth: bool,
    pub view: bool,
    pub rules: Vec<Clause>,
    pub block: syn::Block,
}

// Lexical helper parameters have no representation in the guest ABI.
// A client and an SDK service can legitimately have the same short name.
#[derive(Clone)]
pub(super) enum SdkParameter {
    // A generic owner may contribute its own endpoint type.
    PrngRange(Box<syn::Type>),
    Service {
        owner: String,
        shared: bool,
    },
    Event {
        owner: String,
        shared: bool,
        permanent: BTreeSet<String>,
    },
    Client {
        owner: String,
        shared: bool,
        mutable: bool,
    },
}

fn string_value(meta: &syn::MetaNameValue) -> Option<String> {
    if let syn::Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Str(s),
        ..
    }) = &meta.value
    {
        return Some(s.value());
    }
    None
}

pub(super) fn syn_diagnostic(error: syn::Error) -> String {
    error.to_string()
}

// Mirror the deterministic subset of the SDK's MacroString parser. Only
// concat! permits non-string literals. Inspect stringify! tokens as data,
// never evaluate an environment, include or user macro inside a value.
fn metadata_value(expr: &syn::Expr, nested: bool) -> Option<String> {
    use syn::{Expr, Lit};
    match expr {
        Expr::Lit(l) => match &l.lit {
            Lit::Str(s) if s.suffix().is_empty() => Some(s.value()),
            Lit::Char(c) if nested && c.suffix().is_empty() => Some(c.value().to_string()),
            Lit::Int(i)
                if nested
                    && matches!(
                        i.suffix(),
                        "" | "i8"
                            | "i16"
                            | "i32"
                            | "i64"
                            | "i128"
                            | "u8"
                            | "u16"
                            | "u32"
                            | "u64"
                            | "u128"
                            | "f16"
                            | "f32"
                            | "f64"
                            | "f128"
                    ) =>
            {
                Some(i.base10_digits().to_owned())
            }
            Lit::Float(f)
                if nested && matches!(f.suffix(), "" | "f16" | "f32" | "f64" | "f128") =>
            {
                Some(f.base10_digits().to_owned())
            }
            Lit::Bool(b) if nested => Some(b.value.to_string()),
            _ => None,
        },
        Expr::Macro(m) if m.mac.path.is_ident("stringify") => Some(m.mac.tokens.to_string()),
        Expr::Macro(m) if m.mac.path.is_ident("concat") => m
            .mac
            .parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated)
            .ok()?
            .iter()
            .map(|arg| metadata_value(arg, true))
            .collect(),
        _ => None,
    }
}

fn metadata(m: &syn::Macro, defs: &mut Defs) -> Res<()> {
    let args = m
        .parse_body_with(Punctuated::<syn::MetaNameValue, Token![,]>::parse_terminated)
        .map_err(syn_diagnostic)?;
    let (mut key, mut val) = (None, None);
    for a in args {
        let text = if a.path.is_ident("val") {
            metadata_value(&a.value, false)
        } else {
            string_value(&a)
        }
        .ok_or(
            "contractmeta! requires literal strings or a deterministic concat! or stringify! value",
        )?;
        if a.path.is_ident("key") && key.is_none() {
            key = Some(text);
        } else if a.path.is_ident("val") && val.is_none() {
            val = Some(text);
        } else {
            return Err("use contractmeta!(key = \"...\", val = \"...\")".into());
        }
    }
    let (Some(key), Some(val)) = (key, val) else {
        return Err("contractmeta! needs both key and val".into());
    };
    if BUILD_METADATA.iter().any(|(reserved, _)| *reserved == key) {
        return Err(format!(
            "contract metadata key {key:?} is reserved for automatic Rattle build metadata"
        ));
    }
    if defs.metadata.insert(key.clone(), val).is_some() {
        return Err(format!("duplicate contract metadata key {key:?}"));
    }
    Ok(())
}

fn docs(attrs: &[Attribute]) -> stellar_xdr::StringM<1024> {
    let mut lines = vec![];
    for attr in attrs.iter().filter(|a| a.path().is_ident("doc")) {
        if let syn::Meta::NameValue(v) = &attr.meta {
            if let Some(text) = string_value(v) {
                lines.push(text.trim().to_owned());
            }
        }
    }
    let mut doc = lines.join("\n");
    let mut end = doc.len().min(1024);
    while !doc.is_char_boundary(end) {
        end -= 1;
    }
    doc.truncate(end);
    doc.try_into().unwrap()
}

/// Skip these when selecting SDK macros. Keep the actual attributes so
/// `docs` can still include exported documentation in the contract spec.
fn is_doc_or_lint(a: &Attribute) -> bool {
    a.path().is_ident("doc") || crate::rust_lints::is_level(&a.meta)
}

fn attribute(attrs: &[Attribute]) -> syn::Result<String> {
    let mut tags = attrs.iter().filter(|a| !is_doc_or_lint(a));
    let Some(attr) = tags.next() else {
        return Ok(String::new());
    };
    if let Some(other) = tags.next() {
        return Err(syn::Error::new(
            other.span(),
            "unexpected additional attribute",
        ));
    }
    if !matches!(attr.meta, syn::Meta::Path(_))
        && !(matches!(attr.meta, syn::Meta::List(_))
            && (attr.path().is_ident("contractclient")
                || attr.path().is_ident("contractargs")
                || attr.path().is_ident("contracttrait")
                || attr.path().is_ident("contractspecfn")
                || attr.path().is_ident("contractevent")))
    {
        return Err(syn::Error::new(
            attr.span(),
            "unsupported Soroban attribute options",
        ));
    }
    attr.path()
        .get_ident()
        .map(ToString::to_string)
        .ok_or_else(|| syn::Error::new(attr.span(), "expected a Soroban attribute"))
}

fn type_attribute(attrs: &[Attribute], numbered: bool) -> Res<(String, bool)> {
    let mut default = false;
    let mut tags = vec![];
    for a in attrs {
        if a.path().is_ident("repr")
            && numbered
            && a.parse_args::<Ident>().is_ok_and(|n| n == "u32")
        {
            continue;
        }
        if a.path().is_ident("derive") {
            let traits = a
                .parse_args_with(Punctuated::<Ident, Token![,]>::parse_terminated)
                .map_err(syn_diagnostic)?;
            for name in traits {
                if name == "Default" && !default {
                    default = true;
                    continue;
                }
                if !matches!(
                    &*name.to_string(),
                    "Clone" | "Copy" | "Debug" | "Eq" | "PartialEq" | "Ord" | "PartialOrd" | "Hash"
                ) {
                    return Err(format!("unsupported derive {name}"));
                }
            }
        } else {
            tags.push(a.clone())
        }
    }
    Ok((attribute(&tags).map_err(syn_diagnostic)?, default))
}

// These crate headers select no_std for the production Soroban guest.
// A direct build has no Cargo feature selection. Other predicates and
// other attributes must still pass through the migration configuration.
pub(super) fn guest_header(a: &Attribute) -> bool {
    use syn::Meta;
    if !a.path().is_ident("cfg_attr") {
        return a.path().is_ident("no_std") && matches!(a.meta, Meta::Path(_));
    }
    let Ok(items) = a.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated) else {
        return false;
    };
    let mut it = items.iter();
    let (Some(condition), Some(Meta::Path(name)), None) = (it.next(), it.next(), it.next()) else {
        return false;
    };
    if !name.is_ident("no_std") {
        return false;
    }
    match condition {
        Meta::List(inner) if inner.path.is_ident("not") => {
            inner.parse_args::<Ident>().is_ok_and(|p| p == "test")
        }
        Meta::NameValue(n) => {
            let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(value),
                ..
            }) = &n.value
            else {
                return false;
            };
            (n.path.is_ident("target_arch") && value.value() == "wasm32")
                || (n.path.is_ident("target_family") && value.value() == "wasm")
        }
        _ => false,
    }
}

impl Parse for File {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut attrs = input.call(Attribute::parse_inner)?;
        // Module documentation can appear on either side of #![no_std].
        // Only docs attached to an exported item belong in its specification.
        attrs.retain(|a| !is_doc_or_lint(a));
        let crate_name = crate_name::take(&mut attrs)?;
        let plain =
            |a: &Attribute, id: &str| a.path().is_ident(id) && matches!(a.meta, syn::Meta::Path(_));
        let dialect = |a: &Attribute| {
            a.path().is_ident("dialect") && a.parse_args::<Ident>().is_ok_and(|id| id == "Rust")
        };
        let valid = match attrs.as_slice() {
            [a] => guest_header(a) || dialect(a),
            [a, b] => dialect(a) && plain(b, "soroban"),
            _ => false,
        };
        if !valid {
            return Err(input.error("start the file with #![dialect(Rust)] or #![no_std]"));
        }
        let mut file = if let Some((expanded, source)) = macros::expand(input)? {
            use syn::parse::Parser;
            // Only ordinary Rust items pass through the SDK's unexpanded
            // member check. Rattle proof clauses have their own grammar.
            let original = if guest_header(&attrs[0]) {
                syn::parse2::<syn::File>(source).ok()
            } else {
                None
            };
            (|input: ParseStream| Self::items(input, original)).parse2(expanded)?
        } else {
            Self::items(input, None)?
        };
        file.1.root = crate_name;
        Ok(file)
    }
}

impl File {
    fn items(input: ParseStream, original: Option<syn::File>) -> syn::Result<Self> {
        let mut layout = modules::Layout::index(input)?;
        if let Some(original) = original {
            layout.check_item_macros(vec![], original.items)?;
        }
        let mut items = vec![];
        let mut traits = traits::Traits::default();
        modules::contents(input, &layout, vec![], &mut items, &mut traits)?;
        authorization::include(&mut layout, &mut items)?;
        traits.resolve(&mut items)?;
        contract::constants::resolve(&mut items)?;
        if layout.needs_executable(&items) {
            let executable = syn::parse_str::<File>(include_str!("stdlib/executable.rt"))?;
            layout.origins.sdk(executable.1.paths.into_keys());
            items.extend(executable.0);
        }
        let token_types = layout.token_types.into_inner();
        if !token_types.is_empty() {
            let token = syn::parse_str::<File>(include_str!("stdlib/token-sdk.rt"))?;
            layout.origins.token(token_types.iter().cloned());
            items.extend(token.0.into_iter().filter(
                |i| matches!(i,Item::Struct(s) if token_types.contains(&s.ident.to_string())),
            ));
        }
        Ok(Self(items, layout.origins))
    }
}

impl Signature {
    // The generated method borrows the Rust input, then applies
    // IntoVal at the call site. Neither reference is an ABI parameter.
    pub(super) fn client_input(&self, ty: &Ty, defs: &Defs) -> Option<Ty> {
        if !self.client_wrapper {
            return None;
        }
        match ty {
            Ty::Text(_) => Some(Ty::String),
            Ty::Slice(t, _) if **t == Ty::U8 => Some(Ty::Bytes),
            _ if defs.guest_write(ty) && defs.sdk_val_bound(ty, "IntoVal") => Some(Ty::Val),
            _ => ty.client_bytes(),
        }
    }

    // The SDK unwraps a syntactic Result<T, E> in the client, before
    // Rust expands aliases. A result alias is the success type itself.
    // SDK marker errors already select a LocalResult in Names::parse.
    fn client_success(&self) -> &Ty {
        match &self.ret {
            Ty::Result(ok, _) | Ty::LocalResult(ok, _) if self.client_result => ok,
            other => other,
        }
    }

    // Only a standalone named client converts a local success type.
    // A handwritten decoder runs on the returned Val. It need not
    // provide an encoder or a public contract type for a reply.
    pub(super) fn client_wire_reply(&self, defs: &Defs) -> Option<Ty> {
        if !self.client_wrapper {
            return None;
        }
        let value = self.client_success();
        if defs.guest_read(value) && defs.sdk_val_bound(value, "TryFromVal") {
            return Some(Ty::Val);
        }
        value.client_bytes()
    }

    // A generated try_* method uses E: TryFrom<Error>. Keep these
    // conversions on the calling side, outside the public result spec.
    // A later contract error declaration can shadow the SDK InvokeError.
    pub(super) fn client_error(&self, defs: &Defs) -> Option<Ty> {
        match &self.ret {
            Ty::Result(_, e) | Ty::LocalResult(_, e)
                if self.client_wrapper && self.client_result =>
            {
                match &**e {
                    Ty::Named(n) if n == "InvokeError" && !defs.types.contains_key(n) => {
                        Some(Ty::InvokeError)
                    }
                    Ty::Val | Ty::CodecError | Ty::ConversionError(types::ConversionKind::Sdk) => {
                        Some((**e).clone())
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // Private calls pass the Rust record itself. Turning each field into
    // a Val here would decode Some(Void) and Ok(Error) too early.
    pub(super) fn local_records(&mut self, defs: &Defs) {
        if !self.public {
            for t in self.args.iter_mut().map(|(_, t)| t).chain([&mut self.ret]) {
                // A shared private slice still contains Rust values. Its
                // elements cross no SDK wire boundary at invocation.
                if let Ty::Slice(item, _) = t {
                    **item = item.as_ref().clone().local(defs);
                    continue;
                }
                // The initial signature parser chose a presence bit using
                // the wire type. For Option<Result<Val, E>> the *inner*
                // result needs that bit instead. Normalize in Rust order,
                // once the SDK and its declared errors are known.
                if let Ty::LocalOption(inner) = &*t {
                    if defs.forwards_val(inner)
                        && matches!(&**inner, Ty::Result(_, e) if e.contract_error(defs))
                    {
                        *t = Ty::Option(inner.clone()).local(defs);
                        continue;
                    }
                }
                if (!defs.contracts.is_empty() && matches!(t, Ty::Array(..) | Ty::Tuple(_)))
                    // FromXdr::Error need not be an SDK contract error.
                    // The private result keeps its own discriminant.
                    || matches!(&*t, Ty::Result(inner, _) if matches!(&**inner,
                        Ty::LocalRecord(_) | Ty::LocalEnum(_) | Ty::GenericRecord(_) | Ty::GenericEnum(_)))
                    || matches!(&*t, Ty::Result(inner, e)
                        if matches!(&**inner, Ty::Option(_)) && defs.forwards_val(inner) && e.contract_error(defs))
                {
                    *t = t.clone().local(defs);
                } else if let Some(local) = defs.record_shape(t, true) {
                    *t = local;
                }
            }
        }
    }
}

impl Defs {
    fn index_tagged_records(&mut self) {
        // Resolve forward declarations and nested records and variants after
        // collecting all layouts. Never recurse into SDK Vec or Map.
        loop {
            let before = self.tagged_records.len();
            for (name, data) in &self.types {
                let tagged = |t: &Ty| self.forwards_val(t) || self.record_shape(t, true).is_some();
                let needed = match data {
                    Data::Struct(fields) | Data::TupleStruct(fields) => {
                        fields.iter().any(|(_, t)| tagged(t))
                    }
                    Data::Union(cases) => cases.values().flatten().any(tagged),
                    Data::Enum(..) => false,
                };
                if needed {
                    self.tagged_records.insert(name.clone());
                }
            }
            if before == self.tagged_records.len() {
                break;
            }
        }
        // An array or tuple of Option<Val> also carries a private
        // discriminant, even in a contract with no record definitions.
        if !self.contracts.is_empty()
            || !self.tagged_records.is_empty()
            || self.names.sdk_extensions.contains("FromXdr")
        {
            let mut functions = std::mem::take(&mut self.functions);
            let mut helpers = std::mem::take(&mut self.helpers);
            for sig in functions
                .values_mut()
                .chain(helpers.values_mut().map(|h| &mut h.signature))
            {
                sig.local_records(self);
            }
            self.functions = functions;
            self.helpers = helpers;
        }
    }
}

// This recognizes a type annotation, never the provenance of a value.
// Only private locals, checked helpers and the reserved callback can use
// this representation. Ordinary ABI parameters still use Names::parse.
pub(super) fn digest_annotation<'a>(mut ty: &'a syn::Type, names: &'a types::Names) -> bool {
    for _ in 0..48 {
        let syn::Type::Path(path) = ty else {
            return false;
        };
        if path.qself.is_some() || path.path.segments.len() != 1 {
            return false;
        }
        let segment = &path.path.segments[0];
        if let Some(alias) = path
            .path
            .get_ident()
            .and_then(|n| names.aliases.get(&n.to_string()))
        {
            ty = alias;
            continue;
        }
        return segment.ident == "Hash"
            && names.owner_generics("Hash").is_none()
            && !names.parameterized.contains_key("Hash")
            && matches!(&segment.arguments,
            syn::PathArguments::AngleBracketed(g) if g.args.len()==1
                && matches!(&g.args[0], syn::GenericArgument::Const(c) if unsigned(c)==Ok(32)));
    }
    false
}

pub(super) fn signature(
    sig: &syn::Signature,
    public: bool,
    types: &types::Names,
    sdk: bool,
) -> Res<Signature> {
    signature_with_client(sig, public, types, sdk, false)
}

fn signature_with_client(
    sig: &syn::Signature,
    public: bool,
    types: &types::Names,
    sdk: bool,
    client_wrapper: bool,
) -> Res<Signature> {
    name(&sig.ident.to_string(), 32)?;
    // Remove only validated lifetimes on SDK input references. The
    // return and any type or const parameters keep their normal checks.
    let mut elided;
    let sig = if public && sdk && sig.generics.lifetimes().next().is_some() {
        elided = sig.clone();
        generic::lifetimes(&mut elided)?;
        &elided
    } else {
        sig
    };
    if !sig.generics.params.is_empty()
        || sig.generics.where_clause.is_some()
        || sig.asyncness.is_some()
        || sig.unsafety.is_some()
        || sig.abi.is_some()
        || sig.variadic.is_some()
    {
        return Err("contract signatures must be concrete, synchronous functions".into());
    }
    let parse_type = |ty| -> Res<Ty> {
        let t = types.parse(ty)?;
        if public {
            return Ok(t);
        }
        // Keep private arguments, borrowed inputs and return values as
        // Rust values. Only the SDK wire representation erases a tag.
        Ok(match t {
            Ty::Option(inner) => (*inner).optional(),
            Ty::Result(ok, err) if *ok == Ty::Val => Ty::LocalResult(ok, err),
            other => other.pointer_word().unwrap_or(other),
        })
    };
    let mut args = vec![];
    let mut borrows_input = false;
    let mut seen = BTreeSet::new();
    for arg in &sig.inputs {
        if let syn::FnArg::Typed(a) = arg {
            if let syn::Pat::Ident(id) = a.pat.as_ref() {
                let key = id.ident.to_string();
                let wire = argument_name(&key, sdk && public);
                name(wire, 30)?;
                if !seen.insert(wire.to_owned()) || key == "result" {
                    return Err(format!("duplicate or reserved argument {key}"));
                }
                // The SDK wrapper decodes the owned argument before lending
                // it to the function. The spec and Wasm still see a value.
                let ty = match &*a.ty {
                    syn::Type::Reference(r)
                        if !public
                            && !client_wrapper
                            && r.mutability.is_none()
                            && r.lifetime.as_ref().is_some_and(|l| l.ident == "static")
                            && matches!(&*r.elem, syn::Type::Path(p) if p.path.is_ident("str")) =>
                    {
                        borrows_input = true;
                        Ty::Text(u32::MAX)
                    }
                    syn::Type::Reference(r)
                        if (!public || sdk) && r.mutability.is_none() && r.lifetime.is_none() =>
                    {
                        borrows_input = true;
                        match &*r.elem {
                            syn::Type::Slice(s) if !public && !client_wrapper => {
                                if id.mutability.is_some() {
                                    return Err("bind a shared slice parameter without mut".into());
                                }
                                Ty::Slice(Box::new(types.parse(&s.elem)?), u32::MAX)
                            }
                            syn::Type::Path(p) if client_wrapper && p.path.is_ident("str") => {
                                Ty::Text(u32::MAX)
                            }
                            syn::Type::Slice(s)
                                if client_wrapper && types.parse(&s.elem)? == Ty::U8 =>
                            {
                                Ty::Slice(Box::new(Ty::U8), u32::MAX)
                            }
                            _ => parse_type(&r.elem)?,
                        }
                    }
                    other => parse_type(other)?,
                };
                args.push((key, ty));
                continue;
            }
        }
        return Err("expected a named contract argument".into());
    }
    // The host checks the signature of every Wasm export at upload.
    // The SDK environment has already been removed from this signature.
    if public && args.len() > 32 {
        return Err(format!(
            "{} has {} arguments. Soroban allows at most 32 arguments per exported function.",
            sig.ident,
            args.len()
        ));
    }
    let ret = match &sig.output {
        syn::ReturnType::Default => Ty::Void,
        syn::ReturnType::Type(_, ty) => parse_type(ty)?,
    };
    if sig.ident == "__constructor"
        && ret != Ty::Void
        && !matches!(&ret, Ty::Result(ok, _) if **ok == Ty::Void)
    {
        return Err("__constructor must return () or Result<(), E>".into());
    }
    Ok(Signature {
        args,
        borrows_input,
        ret,
        has_output: matches!(sig.output, syn::ReturnType::Type(..)),
        client_result: false,
        client_wrapper,
        public,
    })
}

fn slot(tag: &str, ty: &syn::Type, types: &types::Names) -> Res<Slot> {
    let domain = match tag {
        "temporary" => 0,
        "persistent" | "executable_ref" => 1,
        "instance" => 2,
        _ => {
            return Err(
                "storage needs #[instance], #[persistent], #[temporary] or #[executable_ref]"
                    .into(),
            )
        }
    };
    let layout = if tag == "executable_ref" {
        KeyLayout::Executable
    } else {
        KeyLayout::Declared
    };
    if let syn::Type::Path(path) = ty {
        if let Some(part) = path.path.segments.last().filter(|p| p.ident == "Table") {
            if let syn::PathArguments::AngleBracketed(g) = &part.arguments {
                use syn::GenericArgument::Type;
                if let [Type(key), Type(value)] = g.args.iter().collect::<Vec<_>>().as_slice() {
                    return Ok(Slot {
                        domain,
                        layout,
                        keys: vec![types.parse(key)?],
                        value: types.parse(value)?,
                    });
                }
            }
            return Err("Table needs a key and a value type".into());
        }
    }
    Ok(Slot {
        domain,
        layout,
        keys: vec![],
        value: types.parse(ty)?,
    })
}

fn event_options(
    attribute: &Attribute,
    key: &str,
    n: usize,
    sdk: bool,
) -> Res<(Vec<String>, stellar_xdr::ScSpecEventDataFormat, bool)> {
    use stellar_xdr::ScSpecEventDataFormat as Format;
    let mut prefixes = None;
    let mut sparse = None;
    let mut format = None;
    if let syn::Meta::List(_) = &attribute.meta {
        attribute
            .parse_nested_meta(|m| {
                if m.path.is_ident("topics") && m.input.peek(Token![=]) && prefixes.is_none() {
                    let a: syn::ExprArray = m.value()?.parse()?;
                    let items = a
                        .elems
                        .iter()
                        .map(|e| {
                            if let syn::Expr::Lit(syn::ExprLit {
                                lit: syn::Lit::Str(s),
                                ..
                            }) = e
                            {
                                Ok(s.value())
                            } else {
                                Err(m.error("topics must be string literals"))
                            }
                        })
                        .collect::<syn::Result<Vec<_>>>()?;
                    prefixes = Some(items);
                } else if m.path.is_ident("sparse") && sparse.is_none() {
                    sparse = Some(specs::boolean(&m)?);
                } else if m.path.is_ident("data_format") && format.is_none() {
                    let v: syn::LitStr = m.value()?.parse()?;
                    format = Some(match v.value().as_str() {
                        "map" => Format::Map,
                        "vec" => Format::Vec,
                        "single-value" => Format::SingleValue,
                        _ => return Err(m.error("choose map, vec or single-value")),
                    });
                } else if prefixes.is_none()
                    && !m.input.peek(Token![=])
                    && m.path.get_ident().is_some()
                {
                    prefixes = Some(vec![m.path.get_ident().unwrap().to_string()]);
                } else {
                    return Err(m.error("unexpected or repeated event option"));
                }
                Ok(())
            })
            .map_err(|e| {
                format!("expected a symbol for the event prefix or topics and data_format ({e})")
            })?;
    }
    use heck::ToSnakeCase;
    let prefixes =
        prefixes.unwrap_or_else(|| vec![if sdk { key.to_snake_case() } else { key.into() }]);
    if prefixes.len() > 2 {
        return Err("the Stellar event spec supports at most two prefix topics".into());
    }
    for prefix in &prefixes {
        symbol(prefix)?;
    }
    let format = format.unwrap_or(if sdk {
        Format::Map
    } else if n == 1 {
        Format::SingleValue
    } else {
        Format::Vec
    });
    if n > 1 && format == Format::SingleValue {
        return Err("single-value events need exactly one data field or no data".into());
    }
    if sdk && format == Format::Vec && n > 13 {
        return Err("SDK vec events support at most 13 data fields".into());
    }
    if sparse.is_some() && format != Format::Map {
        return Err("sparse requires an event with map data".into());
    }
    Ok((prefixes, format, sparse.unwrap_or(sdk)))
}

fn fields(mut s: syn::ItemStruct, defs: &mut Defs, sdk: bool, interface: bool) -> Res<()> {
    let key = s.ident.to_string();
    let (tag, default) = type_attribute(&s.attrs, false)?;
    if sdk && tag == "contracttype" && s.fields.is_empty() {
        return Err(format!(
            "SDK #[contracttype] struct {key} must have at least one field"
        ));
    }
    // Plain records share field layout with contract types but cannot
    // be serialized through the contract's public interface or storage.
    let template = defs.names.records.contains_key(&key);
    let tag = if template || defs.names.local_records.contains(&key) {
        "contracttype"
    } else {
        &tag
    };
    if default && tag != "contracttype" {
        return Err("derive Default on a contract type struct".into());
    }
    if tag == "contract" {
        if !s.fields.is_empty()
            || matches!(s.fields, syn::Fields::Unnamed(_))
            || !s.generics.params.is_empty()
            || s.generics.where_clause.is_some()
        {
            return Err(
                "use a unit struct for #[contract], for example pub struct Counter;".into(),
            );
        }
        defs.client_types.insert(format!("{key}Client"));
        defs.contracts.insert(key);
        return Ok(());
    }
    if sdk {
        defs.docs.insert(key.clone(), docs(&s.attrs));
    }
    let mut fields = vec![];
    let mut topics = vec![];
    let mut seen = BTreeSet::new();
    let positional = matches!(s.fields, syn::Fields::Unnamed(_));
    if positional && (tag != "contracttype" || s.fields.is_empty()) {
        return Err(
            "use a nonempty tuple struct for a contract type or named fields for an event".into(),
        );
    }
    let borrows = if sdk && tag == "contractevent" {
        event::normalize(&mut s)?
    } else {
        EventBorrows::default()
    };
    for (index, f) in s.fields.iter().enumerate() {
        let id = f
            .ident
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_else(|| index.to_string());
        name(&id, 30)?;
        if !seen.insert(id.clone()) {
            return Err(format!("duplicate field {id}"));
        }
        for attr in &f.attrs {
            if attr.path().is_ident("topic") && tag == "contractevent" {
                if topics.last() == Some(&fields.len()) {
                    return Err(format!("repeated #[topic] on {id}"));
                }
                topics.push(fields.len());
            } else if !is_doc_or_lint(attr) {
                return Err("only event fields can be topics".into());
            }
        }
        if sdk {
            defs.docs.insert(format!("{key}.{id}"), docs(&f.attrs));
        }
        if !template {
            fields.push((id, defs.names.parse(&f.ty)?));
        } else if matches!(f.ty, syn::Type::Reference(_)) {
            return Err("store an owned value in a generic local record".into());
        }
    }
    if template {
        if default {
            defs.names.record_defaults.insert(key);
        }
        return Ok(());
    }
    match tag {
        "contracttype" => {
            if !positional {
                fields.sort_by(|a, b| a.0.cmp(&b.0));
            }
            if default {
                defs.names.record_defaults.insert(key.clone());
            }
            let layout = if positional {
                Data::TupleStruct(fields)
            } else {
                Data::Struct(fields)
            };
            defs.types.insert(key, layout);
        }
        "contractevent" => {
            for (id, ty) in &fields {
                event::validate(&key, ty, id, &borrows)?;
            }
            let prefix = s
                .attrs
                .iter()
                .find(|a| a.path().is_ident("contractevent"))
                .unwrap();
            let (prefixes, format, sparse) =
                event_options(prefix, &key, fields.len() - topics.len(), sdk)?;
            // The SDK constructs the full topic vector from a tuple,
            // including fixed prefixes. Its tuple conversions end at 13.
            let count = topics.len() + prefixes.len();
            if sdk || interface {
                if count > 13 {
                    return Err("SDK events support at most 13 topics including prefixes".into());
                }
            } else if count > 4 {
                return Err(
                    "at most four topics, up to three indexed fields with one prefix".into(),
                );
            }
            defs.events.insert(
                key,
                Event {
                    unit: matches!(s.fields, syn::Fields::Unit),
                    borrows,
                    sparse,
                    prefixes,
                    format,
                    fields,
                    topics,
                },
            );
        }
        _ => return Err("expected #[contracttype] or #[contractevent]".into()),
    }
    Ok(())
}

fn variants(s: syn::ItemEnum, types: &types::Names) -> Res<(Data, Option<String>)> {
    let (tag, default) = type_attribute(
        &s.attrs,
        s.variants.iter().all(|v| v.discriminant.is_some()),
    )?;
    let mut selected = None;
    let error = match tag.as_str() {
        "contracterror" => true,
        "contracttype" => false,
        _ => return Err("expected #[contracterror] or #[contracttype]".into()),
    };
    let mut cases = BTreeMap::new();
    let mut variants = BTreeMap::new();
    let mut codes = BTreeSet::new();
    for v in s.variants {
        let id = v.ident.to_string();
        name(&id, if v.discriminant.is_some() { 60 } else { 32 })?;
        if cases.contains_key(&id) || variants.contains_key(&id) {
            return Err(format!("duplicate variant {id}"));
        }
        for attr in v.attrs.iter().filter(|a| a.path().is_ident("default")) {
            if !default
                || selected.is_some()
                || !matches!(attr.meta, syn::Meta::Path(_))
                || !matches!(v.fields, syn::Fields::Unit)
                || v.attrs.iter().any(|a| a.path().is_ident("non_exhaustive"))
            {
                return Err(
                    "use #[default] on one exhaustive unit variant with #[derive(Default)]".into(),
                );
            }
            selected = Some(id.clone());
        }
        match (v.discriminant, v.fields) {
            (Some((_, e)), syn::Fields::Unit) => {
                let n = unsigned(&e)?;
                if !codes.insert(n) {
                    return Err(format!("duplicate enum value {n}"));
                }
                cases.insert(id, n);
            }
            (None, f) if !error && !matches!(f, syn::Fields::Named(_)) => {
                variants.insert(
                    id,
                    f.iter().map(|v| types.parse(&v.ty)).collect::<Res<_>>()?,
                );
            }
            _ => return Err("expected explicit integer codes or unnumbered tuple variants".into()),
        }
    }
    if default && selected.is_none() {
        return Err("derive Default on a contract type struct or mark one unit enum variant with #[default]".into());
    }
    let layout = match (cases.is_empty(), variants.is_empty()) {
        (true, false) => Data::Union(variants),
        (false, true) => Data::Enum(cases, error),
        _ => return Err("use either integer codes or tuple variants in a nonempty enum".into()),
    };
    Ok((layout, selected))
}

impl File {
    pub fn declarations(mut self) -> Res<(Defs, Vec<Body>)> {
        let mut defs = Defs {
            origins: self.1,
            ..Default::default()
        };
        let mut bodies = vec![];
        let mut functions = vec![];
        let mut names = BTreeSet::new();
        let mut targets = vec![];
        let mut aliases = vec![];
        let mut conversions = vec![];
        let mut services = services::Index::default();
        let mut groups = vec![];
        specs::owners(&mut self.0)?;
        receivers::index(&mut self.0, &mut defs)?;
        let sdk = self.0.iter().any(|i| matches!(i, Item::Impl(..)));
        // Generated interfaces preserve SDK events and declaration order
        // even when the source has no local implementation.
        let interface = self.0.iter().any(|item| {
            matches!(item, Item::Trait(t, _) if t.attrs.iter().any(|a| a.path().is_ident("contractinterface")))
        });
        // Adding a conformance trait to a local dialect implementation
        // must leave its existing canonical Wasm unchanged.
        let preserve_order =
            sdk || interface && !self.0.iter().any(|i| matches!(i, Item::Function(_)));
        for item in &self.0 {
            if let Item::Solidity(name, fields) = item {
                defs.names.solidity.insert(name.clone(), fields.clone());
            }
            if let Item::Alias(t) = item {
                if t.generics.where_clause.is_some() || t.attrs.iter().any(|a| !is_doc_or_lint(a)) {
                    return Err("type aliases must name a concrete Soroban type".into());
                }
                if t.generics.params.is_empty() {
                    defs.names
                        .aliases
                        .insert(t.ident.to_string(), *t.ty.clone());
                } else if client_names::parameter(t).is_none() {
                    generic::validate_alias(t)?;
                    defs.names
                        .parameterized
                        .insert(t.ident.to_string(), t.clone());
                }
            }
            if matches!(item, Item::Enum(e) if e.ident == "ScError")
                || matches!(item, Item::Struct(s) if s.ident == "ScError")
            {
                defs.names.declares_sc_error = true;
            }
            if matches!(item, Item::Enum(e) if e.ident=="Error" && e.attrs.iter().any(|a|a.path().is_ident("contracterror")))
            {
                defs.names.error_enum = true;
            }
        }
        // A contract field may name a projected alias declared later.
        // Resolve what we can before reading layouts, then re-evaluate
        // the original aliases with all type names and codecs in scope.
        if !defs.names.aliases.is_empty() {
            defs.resolve_sdk_aliases(false)?;
        }
        for item in self.0 {
            let (key, limit) = match &item {
                Item::Impl(target, ..) | Item::SpecOwner(target) => (target.clone(), 1024),
                Item::Function(f) => (f.sig.ident.to_string(), 32),
                Item::Conditions(g) => (g.name.to_string(), 1024),
                Item::Static(_, id, _) => (id.clone(), 32),
                Item::Struct(s) => (s.ident.to_string(), 1024),
                Item::Enum(e) => (e.ident.to_string(), 1024),
                Item::Trait(t, _) => (t.ident.to_string(), 1024),
                Item::Constant(None, c) => (c.ident.to_string(), 32),
                Item::Constant(Some(owner), c) => (format!("{owner}::{}", c.ident), 1024),
                Item::Alias(t) => (t.ident.to_string(), 1024),
                Item::Solidity(name, _) => (name.clone(), 1024),
                Item::Metadata(_) | Item::Service(_) | Item::Conversion(_) | Item::Invariant(_) => {
                    (String::new(), 0)
                }
            };
            if !matches!(
                item,
                Item::Impl(..)
                    | Item::Metadata(_)
                    | Item::Service(_)
                    | Item::Conversion(_)
                    | Item::Invariant(_)
            ) {
                if let Item::Constant(Some(_), c) = &item {
                    name(&c.ident.to_string(), limit)?;
                } else {
                    name(&key, limit)?;
                }
                if !names.insert(key.clone())
                    || key.starts_with("__rattle_mono")
                    || (Ty::simple(&key).is_some()
                        && !(matches!(&item, Item::Function(f) if f.associated.is_some())
                            && key.as_bytes()[0].is_ascii_lowercase())
                        && !(key == "Error"
                            && defs.names.error_enum
                            && matches!(item, Item::Enum(_))))
                    || matches!(&*key, "old" | "result" | "response" | "Env" | "Self")
                {
                    return Err(format!("duplicate or reserved declaration {key}"));
                }
            }
            let attrs = match &item {
                Item::Struct(s) => Some(&s.attrs),
                Item::Enum(e) => Some(&e.attrs),
                _ => None,
            };
            if attrs.is_some_and(|attrs| {
                attrs.iter().any(|a| {
                    a.path().is_ident("derive")
                        && a.parse_args_with(Punctuated::<Ident, Token![,]>::parse_terminated)
                            .is_ok_and(|v| v.iter().any(|n| n == "Copy"))
                })
            }) {
                defs.copies.insert(key.clone());
            }
            match item {
                Item::Impl(target, ..) => targets.push(target),
                Item::SpecOwner(owner) => services.spec_owner(owner),
                Item::Conditions(g) => groups.push(g),
                Item::Invariant(clause) => defs.invariant_declarations.push(clause),
                Item::Alias(alias) => aliases.push(alias),
                Item::Solidity(..) => {}
                Item::Metadata(m) => metadata(&m.mac, &mut defs)?,
                Item::Function(body) => functions.push(body),
                Item::Conversion(c) => conversions.push(c),
                Item::Static(tag, _, ty) => {
                    let slot = slot(&tag, &ty, &defs.names)?;
                    if slot.layout == KeyLayout::Executable {
                        if slot.keys != [Ty::String] || slot.value != Ty::BytesN(32) {
                            return Err(
                                "executable references require Table<String, BytesN<32>>".into()
                            );
                        }
                        // The protocol keys this space by tag alone. Two
                        // differently named tables would alias in the host.
                        if defs
                            .storage
                            .values()
                            .any(|other| other.layout == KeyLayout::Executable)
                        {
                            return Err("declare only one executable reference table".into());
                        }
                    }
                    defs.storage.insert(key, slot);
                }
                Item::Struct(s) => fields(s, &mut defs, sdk, interface)?,
                Item::Enum(_) if defs.names.local_enums.contains_key(&key) => {
                    let template = &defs.names.local_enums[&key];
                    if template.generics.params.is_empty() {
                        let layout = template.resolve(|t| defs.names.parse(t))?;
                        defs.local_enums.insert(key, layout);
                    }
                }
                Item::Enum(s) => {
                    if preserve_order {
                        defs.docs.insert(key.clone(), docs(&s.attrs));
                        let mut order = Vec::new();
                        for variant in &s.variants {
                            let id = variant.ident.to_string();
                            defs.docs
                                .insert(format!("{key}.{id}"), docs(&variant.attrs));
                            order.push(id);
                        }
                        defs.variant_order.insert(key.clone(), order);
                    }
                    let (layout, default) = variants(s, &defs.names)?;
                    if let Some(id) = default {
                        defs.enum_defaults.insert(key.clone(), id);
                    }
                    defs.types.insert(key, layout);
                }
                Item::Constant(_, c) => {
                    let ty = match (&*c.ty, &*c.expr) {
                        (
                            syn::Type::Reference(r),
                            syn::Expr::Lit(syn::ExprLit {
                                lit: syn::Lit::ByteStr(bytes),
                                ..
                            }),
                        ) if r.mutability.is_none()
                            && matches!(&*r.elem,syn::Type::Slice(s) if matches!(&*s.elem,syn::Type::Path(p) if p.path.is_ident("u8"))) =>
                        {
                            Ty::BytesN(bytes.value().len() as u32)
                        }
                        (syn::Type::Path(p), _) if p.path.is_ident("usize") => Ty::U32,
                        (syn::Type::Path(p), _) if p.path.is_ident("isize") => Ty::I32,
                        (
                            syn::Type::Reference(r),
                            syn::Expr::Lit(syn::ExprLit {
                                lit: syn::Lit::Str(_),
                                ..
                            }),
                        ) if r.mutability.is_none()
                            && matches!(&*r.elem,syn::Type::Path(p) if p.path.is_ident("str")) =>
                        {
                            defs.static_strings.insert(key.clone());
                            Ty::String
                        }
                        _ => defs.names.parse(&c.ty)?,
                    };
                    if defs.names.pointer_annotation(&c.ty) {
                        defs.names.pointer_values.insert(key.clone());
                    }
                    let ty = ty.pointer_word().unwrap_or(ty);
                    defs.constants.insert(key, (ty, *c.expr));
                }
                Item::Trait(t, results) => contract::services(
                    &mut defs,
                    &mut names,
                    services::Declaration::on_trait(t, &results)?,
                    sdk,
                    &mut services,
                )?,
                Item::Service(d) => {
                    contract::services(&mut defs, &mut names, d, sdk, &mut services)?
                }
            }
        }
        for alias in &aliases {
            if alias.generics.params.is_empty() {
                defs.names
                    .aliases
                    .insert(alias.ident.to_string(), *alias.ty.clone());
            }
        }
        // A helper can precede the generated client it takes, including
        // through a lifetime alias. Resolve these before parsing signatures.
        client_names::resolve(&mut defs, aliases)?;
        // A conversion may forward the error of another implementation
        // declared later, directly or through a projected alias.
        functions.extend(contract::conversions::register_all(&mut defs, conversions)?);
        defs.resolve_sdk_aliases(true)?;
        defs.validate_sdk_extensions()?;
        defs.validate_argument_markers()?;
        for body in functions {
            let mut f = *body;
            let key = f.sig.ident.to_string();
            if let Some(owner) = &f.associated {
                defs.associated.insert(key.clone(), owner.clone());
            }
            if !f.public {
                let offset = usize::from(
                    matches!(f.sig.inputs.first(), Some(syn::FnArg::Typed(arg)) if contract::environment(&arg.ty)),
                );
                frontend::Helper::index_handles(&mut f, &defs, offset)?;
                generic::lifetimes(&mut f.sig)?;
            }
            let shared_env = matches!(f.sig.inputs.first(), Some(syn::FnArg::Typed(a))
                if matches!(&*a.ty, syn::Type::Reference(_)));
            if let Some(env) = contract::take_env(&mut f.sig)? {
                if f.handles.values().any(|(name, _)| name == &env) {
                    return Err(format!("SDK handle shadows environment argument {env}"));
                }
                defs.environments.insert(key.clone(), (env, shared_env));
            }
            if f.public
                && (key == "memory"
                    || key.starts_with("__") && !matches!(&*key, "__constructor" | "__check_auth"))
            {
                return Err(format!("reserved contract entry {key}"));
            }
            if f.view {
                defs.views.insert(key.clone());
            }
            defs.docs.insert(key.clone(), f.doc.clone());
            if !f.public {
                f.callbacks = callables::Layout::extract(&mut f.sig)?;
            }
            if !f.public && (!f.sig.generics.params.is_empty() || !f.callbacks.slots.is_empty()) {
                if !f.rules.is_empty() {
                    return Err(
                        "place obligations on the public entry that calls this helper".into(),
                    );
                }
                generic::Parameters::in_scope(&f.sig.generics, &defs.names)?;
                defs.templates.insert(key, f);
                continue;
            }
            // SDK contractimpl rejects qualified paths in export signatures.
            // A private Rust helper can use them directly, and concrete
            // aliases still pass through the ordinary ABI checks.
            if !f.public || !sdk {
                defs.resolve_sdk_signature(&mut f.sig)?;
            }
            if let Some(helper) = frontend::Helper::parse(&f, &defs.names, sdk)? {
                defs.helpers.insert(key, helper);
                continue;
            }
            if let syn::ReturnType::Type(_, ty) = &f.sig.output {
                if !f.public && defs.names.pointer_annotation(ty) {
                    defs.names.pointer_values.insert(key.clone());
                }
            }
            let mut signature = signature(&f.sig, f.public, &defs.names, sdk)?;
            signature.client_result = f.client_result;
            defs.functions.insert(key, signature);
            bodies.push(f);
        }
        defs.index_tagged_records();
        enums::validate(&defs)?;
        // Resolve concrete defaults only once all referenced records and
        // local enums exist. Generic defaults use their concrete arguments.
        for name in &defs.names.record_defaults {
            if defs.types.contains_key(name) {
                defs.default_value(&defs.names.record(name))?;
            }
        }
        contract::generated(&mut defs, &names)?;
        services.validate(&defs)?;
        for target in targets {
            if !defs.contracts.contains(&target) {
                return Err(format!("impl {target} must match the #[contract] struct"));
            }
        }
        if !defs.contracts.is_empty() && bodies.iter().any(|f| f.public && f.associated.is_none()) {
            return Err(
                "put every export inside #[contractimpl] when using a contract struct".into(),
            );
        }
        // Only SDK declarations produce the Rust SDK's SpecTypeDef. Local
        // carriers and storage expressions can keep independent tags.
        let check_spec = |ty: &Ty| -> Res<()> {
            ty.require_abi_width()?;
            ty.spec_shape(sdk)
        };
        for (sig, wire) in defs
            .functions
            .values()
            .chain(defs.helpers.values().map(|h| &h.signature))
            .map(|s| (s, s.public))
            .chain(
                defs.clients
                    .values()
                    .chain(defs.builders.values())
                    .chain(defs.spec_functions.values())
                    .chain(defs.interfaces.values())
                    .map(|s| (s, true)),
            )
        {
            let local_error = sig.client_error(&defs).is_some();
            if wire {
                for (_, ty) in &sig.args {
                    check_spec(sig.client_input(ty, &defs).as_ref().unwrap_or(ty))?;
                }
                let payload = sig.client_wire_reply(&defs);
                match &sig.ret {
                    Ty::Result(ok, e) | Ty::LocalResult(ok, e)
                        if sig.client_result && (local_error || payload.is_some()) =>
                    {
                        // Preserve all the existing Result shape checks
                        // on the wire. The host supplies an SDK Error.
                        let ok = payload.map(Box::new).unwrap_or_else(|| ok.clone());
                        let err = if local_error {
                            Box::new(Ty::Error)
                        } else {
                            e.clone()
                        };
                        check_spec(&Ty::Result(ok, err))?;
                    }
                    _ => check_spec(payload.as_ref().unwrap_or(&sig.ret))?,
                }
            }
            for (n, t) in &sig.args {
                if defs.storage.contains_key(n) {
                    return Err(format!("argument shadows storage {n}"));
                }
                t.valid(&defs)?;
            }
            let output = if local_error {
                sig.client_success()
            } else {
                &sig.ret
            };
            output.valid(&defs)?;
        }
        for slot in defs.storage.values() {
            slot.value.require_abi_width()?;
            slot.value.valid(&defs)?;
            for k in &slot.keys {
                k.require_abi_width()?;
                k.valid(&defs)?;
            }
        }
        for (key, t) in &defs.types {
            match t {
                Data::Struct(f) | Data::TupleStruct(f) => {
                    for (_, ty) in f {
                        if !defs.names.local_records.contains(key) {
                            check_spec(ty)?;
                        }
                        ty.valid(&defs)?
                    }
                }
                Data::Union(cases) => {
                    for ty in cases.values().flatten() {
                        check_spec(ty)?;
                        ty.valid(&defs)?
                    }
                }
                _ => {}
            }
        }
        for e in defs.events.values() {
            for (_, ty) in &e.fields {
                check_spec(ty)?;
                ty.valid(&defs)?;
            }
        }
        for t in defs.names.aliases.values() {
            if digest_annotation(t, &defs.names) || frontend::Helper::service_alias(t, &defs.names)?
            {
                continue;
            }
            let parsed = defs.names.parse(t)?;
            parsed.pointer_word().unwrap_or(parsed).valid(&defs)?;
        }
        for ((_, owner), aliases) in &defs.names.associated {
            if defs.names.owner_generics(owner).is_none() {
                for ty in aliases.values() {
                    defs.names.parse(ty)?.valid(&defs)?;
                }
            }
        }
        for (ty, _) in defs.constants.values() {
            ty.valid(&defs)?
        }
        for group in groups {
            defs.groups
                .insert(group.name.to_string(), group.check(&defs)?);
        }
        Ok((defs, bodies))
    }
}
