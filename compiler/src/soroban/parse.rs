//! Parse Rattle's Rust dialect with Soroban declarations and inline clauses.
//! syn handles ordinary Rust expressions. Only the syntax accepted by the
//! type checker has a lowering. There is no Rust macro expansion or FFI.
mod conditions;
mod contract;
pub(super) use conditions::Group;
pub(super) type Clause = (Ident, Vec<syn::Expr>);
use super::*;
use syn::{
    braced,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    spanned::Spanned,
    Attribute, Ident, Token, Visibility,
};

pub struct File(Vec<Item>);
enum Item {
    Function(Body),
    Conditions(conditions::Declaration),
    Impl(String),
    Static(String, String, syn::Type),
    Struct(syn::ItemStruct),
    Enum(syn::ItemEnum),
    Trait(syn::ItemTrait),
    Constant(syn::ItemConst),
    Alias(syn::ItemType),
    Metadata(syn::ItemMacro),
}

#[derive(Clone)]
pub struct Body {
    pub doc: stellar_xdr::StringM<1024>,
    pub sig: syn::Signature,
    pub public: bool,
    pub associated: bool,
    pub custom_auth: bool,
    pub view: bool,
    pub rules: Vec<Clause>,
    pub block: syn::Block,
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

fn metadata(m: &syn::Macro, defs: &mut Defs) -> Res<()> {
    let args = m
        .parse_body_with(Punctuated::<syn::MetaNameValue, Token![,]>::parse_terminated)
        .map_err(|e| e.to_string())?;
    let (mut key, mut val) = (None, None);
    for a in args {
        let text = string_value(&a).ok_or("contractmeta! requires literal strings")?;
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

fn attribute(attrs: &[Attribute]) -> syn::Result<String> {
    let mut tags = attrs.iter().filter(|a| !a.path().is_ident("doc"));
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
            && (attr.path().is_ident("contractclient") || attr.path().is_ident("contractevent")))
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
                .map_err(|e| e.to_string())?;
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
    Ok((attribute(&tags).map_err(|e| e.to_string())?, default))
}

impl Parse for File {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut attrs = input.call(Attribute::parse_inner)?;
        // Module documentation can appear on either side of #![no_std].
        // Only docs attached to an exported item belong in its specification.
        attrs.retain(|a| !a.path().is_ident("doc"));
        let plain =
            |a: &Attribute, id: &str| a.path().is_ident(id) && matches!(a.meta, syn::Meta::Path(_));
        let dialect = |a: &Attribute| {
            a.path().is_ident("dialect") && a.parse_args::<Ident>().is_ok_and(|id| id == "Rust")
        };
        let valid = match attrs.as_slice() {
            [a] => plain(a, "no_std") || dialect(a),
            [a, b] => dialect(a) && plain(b, "soroban"),
            _ => false,
        };
        if !valid {
            return Err(input.error("start the file with #![dialect(Rust)] or #![no_std]"));
        }
        let mut items = vec![];
        let mut auth = false;
        while !input.is_empty() {
            let look = input.fork();
            look.call(Attribute::parse_outer)?;
            look.parse::<Visibility>()?;
            if look.peek(Token![fn]) {
                items.push(Item::Function(contract::function(input, false)?));
            } else if look.peek(Token![impl]) {
                contract::implementation(input, &mut items)?;
            } else if look.peek(Ident) && look.parse::<Ident>()? == "conditions" {
                items.push(Item::Conditions(input.parse()?));
            } else if look.peek(Token![static]) {
                let tag = attribute(&input.call(Attribute::parse_outer)?)?;
                input.parse::<Token![static]>()?;
                let slot = input.parse::<Ident>()?.to_string();
                input.parse::<Token![:]>()?;
                let ty = input.parse()?;
                input.parse::<Token![;]>()?;
                items.push(Item::Static(tag, slot, ty));
            } else {
                let item = match input.parse::<syn::Item>()? {
                    syn::Item::Use(u) if contract::sdk_import(&u) => {
                        if !auth && contract::auth_import(&u.tree) {
                            items.extend(syn::parse_str::<File>(include_str!("stdlib/auth.rt"))?.0);
                            auth = true;
                        }
                        continue;
                    }
                    syn::Item::Struct(s) => Item::Struct(s),
                    syn::Item::Enum(e) => Item::Enum(e),
                    syn::Item::Const(c) => Item::Constant(c),
                    syn::Item::Type(t) => Item::Alias(t),
                    syn::Item::Macro(m) if m.mac.path.is_ident("contractmeta") && m.attrs.is_empty() => Item::Metadata(m),
                    syn::Item::Trait(t) => Item::Trait(t),
                    other => return Err(syn::Error::new(
                        other.span(),
                        "expected a function, storage slot, constant, data type, event or contract client",
                    )),
                };
                items.push(item);
            }
        }
        Ok(Self(items))
    }
}

fn signature(
    sig: &syn::Signature,
    public: bool,
    types: &types::Names,
    sdk: bool,
) -> Res<Signature> {
    name(&sig.ident.to_string(), 32)?;
    if !sig.generics.params.is_empty()
        || sig.generics.where_clause.is_some()
        || sig.asyncness.is_some()
        || sig.unsafety.is_some()
        || sig.abi.is_some()
        || sig.variadic.is_some()
    {
        return Err("contract signatures must be concrete, synchronous functions".into());
    }
    let mut args = vec![];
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
                // Internal helpers take immutable references to existing
                // Soroban values. No reference crosses a public boundary.
                let ty = match &*a.ty {
                    syn::Type::Reference(r)
                        if !public && r.mutability.is_none() && r.lifetime.is_none() =>
                    {
                        &*r.elem
                    }
                    other => other,
                };
                args.push((key, types.parse(ty)?));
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
        syn::ReturnType::Type(_, ty) => types.parse(ty)?,
    };
    if sig.ident == "__constructor" && ret != Ty::Void {
        return Err("__constructor must return ()".into());
    }
    Ok(Signature { args, ret, public })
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
) -> Res<(Vec<String>, stellar_xdr::ScSpecEventDataFormat)> {
    use stellar_xdr::ScSpecEventDataFormat as Format;
    let mut prefixes = None;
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
    if n != 1 && format == Format::SingleValue {
        return Err("single-value events need exactly one data field".into());
    }
    Ok((prefixes, format))
}

fn fields(s: syn::ItemStruct, defs: &mut Defs, sdk: bool) -> Res<()> {
    let key = s.ident.to_string();
    let (tag, default) = type_attribute(&s.attrs, false)?;
    if default && tag != "contracttype" {
        return Err("derive Default on a contract type struct".into());
    }
    if tag == "contract" {
        if !matches!(s.fields, syn::Fields::Unit)
            || !s.generics.params.is_empty()
            || s.generics.where_clause.is_some()
        {
            return Err(
                "use a unit struct for #[contract], for example pub struct Counter;".into(),
            );
        }
        if defs.contract.replace(key).is_some() {
            return Err("one contract struct is allowed per Soroban module".into());
        }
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
            } else if !attr.path().is_ident("doc") {
                return Err("only event fields can be topics".into());
            }
        }
        if sdk {
            defs.docs.insert(format!("{key}.{id}"), docs(&f.attrs));
        }
        fields.push((id, defs.names.parse(&f.ty)?));
    }
    match &*tag {
        "contracttype" => {
            if !positional {
                fields.sort_by(|a, b| a.0.cmp(&b.0));
            }
            if default {
                // Only scalar fields and options have intrinsic defaults.
                // Resolve them in wire order without recursing through user types.
                let values = fields
                    .iter()
                    .map(|(_, ty)| Expr::default_value(ty))
                    .collect::<Res<_>>()?;
                let names = if positional {
                    vec![]
                } else {
                    fields.iter().map(|(id, _)| id.clone()).collect()
                };
                defs.defaults.insert(
                    key.clone(),
                    Expr::call(Op::Pack(names), values, Ty::Named(key.clone())),
                );
            }
            let layout = if positional {
                Data::TupleStruct(fields)
            } else {
                Data::Struct(fields)
            };
            defs.types.insert(key, layout);
        }
        "contractevent" => {
            let prefix = s
                .attrs
                .iter()
                .find(|a| a.path().is_ident("contractevent"))
                .unwrap();
            let (prefixes, format) = event_options(prefix, &key, fields.len() - topics.len(), sdk)?;
            if topics.len() + prefixes.len() > 4 {
                return Err(
                    "at most four topics, up to three indexed fields with one prefix".into(),
                );
            }
            defs.events.insert(
                key,
                Event {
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

fn variants(s: syn::ItemEnum, types: &types::Names) -> Res<Data> {
    let (tag, default) = type_attribute(
        &s.attrs,
        s.variants.iter().all(|v| v.discriminant.is_some()),
    )?;
    if default {
        return Err("derive Default on a contract type struct".into());
    }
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
    match (cases.is_empty(), variants.is_empty()) {
        (true, false) => Ok(Data::Union(variants)),
        (false, true) => Ok(Data::Enum(cases, error)),
        _ => Err("use either integer codes or tuple variants in a nonempty enum".into()),
    }
}

impl File {
    pub fn declarations(self) -> Res<(Defs, Vec<Body>)> {
        let mut defs = Defs::default();
        let mut bodies = vec![];
        let mut names = BTreeSet::new();
        let mut targets = vec![];
        let mut groups = vec![];
        let sdk = self.0.iter().any(|i| matches!(i, Item::Impl(_)));
        for item in &self.0 {
            if let Item::Alias(t) = item {
                if !t.generics.params.is_empty()
                    || t.generics.where_clause.is_some()
                    || t.attrs.iter().any(|a| !a.path().is_ident("doc"))
                {
                    return Err("type aliases must name a concrete Soroban type".into());
                }
                defs.names
                    .aliases
                    .insert(t.ident.to_string(), *t.ty.clone());
            }
            if matches!(item, Item::Enum(e) if e.ident=="Error" && e.attrs.iter().any(|a|a.path().is_ident("contracterror")))
            {
                defs.names.error_enum = true;
            }
        }
        for item in self.0 {
            let (key, limit) = match &item {
                Item::Impl(target) => (target.clone(), 1024),
                Item::Function(f) => (f.sig.ident.to_string(), 32),
                Item::Conditions(g) => (g.name.to_string(), 1024),
                Item::Static(_, id, _) => (id.clone(), 32),
                Item::Struct(s) => (s.ident.to_string(), 1024),
                Item::Enum(e) => (e.ident.to_string(), 1024),
                Item::Trait(t) => (t.ident.to_string(), 1024),
                Item::Constant(c) => (c.ident.to_string(), 32),
                Item::Alias(t) => (t.ident.to_string(), 1024),
                Item::Metadata(_) => (String::new(), 0),
            };
            if !matches!(item, Item::Impl(_) | Item::Metadata(_)) {
                name(&key, limit)?;
                if !names.insert(key.clone())
                    || (Ty::simple(&key).is_some()
                        && !(matches!(&item, Item::Function(f) if f.associated)
                            && key.as_bytes()[0].is_ascii_lowercase())
                        && !(key == "Error"
                            && defs.names.error_enum
                            && matches!(item, Item::Enum(_))))
                    || matches!(&*key, "old" | "result" | "response" | "Env" | "Self")
                {
                    return Err(format!("duplicate or reserved declaration {key}"));
                }
            }
            match item {
                Item::Impl(target) => targets.push(target),
                Item::Conditions(g) => groups.push(g),
                Item::Alias(_) => {}
                Item::Metadata(m) => metadata(&m.mac, &mut defs)?,
                Item::Function(mut f) => {
                    if f.associated {
                        defs.associated.insert(key.clone());
                    }
                    if let Some(env) = contract::take_env(&mut f.sig)? {
                        defs.environments.insert(key.clone(), env);
                    }
                    if f.public
                        && (key == "memory"
                            || key.starts_with("__")
                                && !matches!(&*key, "__constructor" | "__check_auth"))
                    {
                        return Err(format!("reserved contract entry {key}"));
                    }
                    if f.view {
                        defs.views.insert(key.clone());
                    }
                    defs.docs.insert(key.clone(), f.doc.clone());
                    defs.functions
                        .insert(key, signature(&f.sig, f.public, &defs.names, sdk)?);
                    bodies.push(f);
                }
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
                Item::Struct(s) => fields(s, &mut defs, sdk)?,
                Item::Enum(s) => {
                    if sdk {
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
                    defs.types.insert(key, variants(s, &defs.names)?);
                }
                Item::Constant(c) => {
                    defs.constants
                        .insert(key, (defs.names.parse(&c.ty)?, *c.expr));
                }
                Item::Trait(t) => {
                    let tag = attribute(&t.attrs).map_err(|e| e.to_string())?;
                    let alias = contract::client_name(&t.attrs, &key)?;
                    if alias != key && !names.insert(alias.clone()) {
                        return Err(format!("duplicate client name {alias}"));
                    }
                    let key = alias;
                    let declarations = match tag.as_str() {
                        "contractclient" => &mut defs.clients,
                        "contractinterface" => &mut defs.interfaces,
                        _ => {
                            return Err("expected #[contractclient] or #[contractinterface]".into())
                        }
                    };
                    if !t.generics.params.is_empty()
                        || !t.supertraits.is_empty()
                        || t.generics.where_clause.is_some()
                    {
                        return Err(
                            "contract traits require concrete signatures without inheritance"
                                .into(),
                        );
                    }
                    for item in t.items {
                        if let syn::TraitItem::Fn(mut f) = item {
                            contract::take_env(&mut f.sig)?;
                            let method = format!("{key}::{}", f.sig.ident);
                            let id = f.sig.ident.to_string();
                            if id.starts_with("__")
                                && (tag == "contractclient"
                                    || !matches!(id.as_str(), "__constructor" | "__check_auth"))
                            {
                                return Err(format!("reserved contract entry {id}"));
                            }
                            if f.default.is_none()
                                && declarations
                                    .insert(method, signature(&f.sig, true, &defs.names, sdk)?)
                                    .is_none()
                            {
                                continue;
                            }
                        }
                        return Err(
                            "interfaces and clients contain unique method signatures only".into(),
                        );
                    }
                }
            }
        }
        for target in targets {
            if defs.contract.as_deref() != Some(&target) {
                return Err(format!("impl {target} must match the #[contract] struct"));
            }
        }
        if defs.contract.is_some() && bodies.iter().any(|f| f.public && !f.associated) {
            return Err(
                "put every export inside #[contractimpl] when using a contract struct".into(),
            );
        }
        for sig in defs
            .functions
            .values()
            .chain(defs.clients.values())
            .chain(defs.interfaces.values())
        {
            for (n, t) in &sig.args {
                if defs.storage.contains_key(n) {
                    return Err(format!("argument shadows storage {n}"));
                }
                t.valid(&defs)?;
            }
            sig.ret.valid(&defs)?;
        }
        for slot in defs.storage.values() {
            slot.value.valid(&defs)?;
            for k in &slot.keys {
                k.valid(&defs)?;
            }
        }
        for t in defs.types.values() {
            match t {
                Data::Struct(f) | Data::TupleStruct(f) => {
                    for (_, ty) in f {
                        ty.valid(&defs)?
                    }
                }
                Data::Union(cases) => {
                    for ty in cases.values().flatten() {
                        ty.valid(&defs)?
                    }
                }
                _ => {}
            }
        }
        for e in defs.events.values() {
            for (_, ty) in &e.fields {
                ty.valid(&defs)?;
            }
        }
        for t in defs.names.aliases.values() {
            defs.names.parse(t)?.valid(&defs)?;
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
