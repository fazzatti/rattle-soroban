//! SDK client attributes name a generated type. An impl_only block adds
//! methods to that type, including when it is imported or declared later.
use super::*;
use syn::ext::IdentExt;

// SDK 30.1's HasFnsItem accepts both a trait and an impl. Take a copy
// of each public signature before receiver lowering renames local methods.
// The original implementation remains available for ordinary calls.
pub(super) struct Declaration {
    pub attrs: Vec<Attribute>,
    pub methods: Vec<Method>,
    pub owner: Option<String>,
    pub default_name: String,
}

pub(super) struct Method {
    pub doc: stellar_xdr::StringM<1024>,
    pub sig: syn::Signature,
    pub client_result: bool,
}

impl Declaration {
    pub fn on_impl(owner: &Ident, attrs: Vec<Attribute>) -> Option<Self> {
        (!attrs.is_empty()).then(|| Self {
            attrs,
            methods: vec![],
            owner: Some(owner.to_string()),
            default_name: String::new(),
        })
    }

    pub fn push(&mut self, body: &Body) {
        self.methods.push(Method {
            doc: body.doc.clone(),
            sig: body.sig.clone(),
            client_result: body.client_result,
        });
    }

    pub fn on_trait(t: syn::ItemTrait, results: &BTreeSet<String>) -> Res<Self> {
        if !t.generics.params.is_empty()
            || !t.supertraits.is_empty()
            || t.generics.where_clause.is_some()
        {
            return Err("contract traits require concrete signatures without inheritance".into());
        }
        // SDK HasFnsItem collects the signature of every method, including
        // defaults. A user of the generated client still calls the callee.
        // Legacy Rattle signature-only declarations remain strict.
        let sdk = t.attrs.iter().any(|a| {
            a.path().is_ident("contractargs")
                || a.path().is_ident("contractspecfn")
                || (a.path().is_ident("contractclient")
                    && options(a).is_ok_and(|o| o.name.is_some()))
        });
        let mut methods = vec![];
        let mut members = BTreeSet::new();
        for item in t.items {
            // SDK syn_ext::trait_methods selects only functions. Associated
            // metadata stays on the Rust trait and does not produce client
            // methods, argument builders or contract spec entries.
            let (type_name, id) = match item {
                syn::TraitItem::Fn(f) if f.default.is_none() || sdk => {
                    let id = f.sig.ident.unraw();
                    methods.push(Method {
                        doc: docs(&f.attrs),
                        client_result: results.contains(&f.sig.ident.to_string()),
                        sig: f.sig,
                    });
                    (false, id)
                }
                syn::TraitItem::Const(c)
                    if sdk
                        && c.attrs.iter().all(is_doc_or_lint)
                        && c.generics.params.is_empty()
                        && c.generics.where_clause.is_none() =>
                {
                    (false, c.ident.unraw())
                }
                syn::TraitItem::Type(a)
                    if sdk
                        && a.attrs.iter().all(is_doc_or_lint)
                        && a.generics.params.is_empty()
                        && a.generics.where_clause.is_none()
                        && a.default.is_none()
                        && a.bounds.is_empty() =>
                {
                    (true, a.ident.unraw())
                }
                _ => {
                    return Err(
                        "interfaces and clients contain unique method signatures only".into(),
                    )
                }
            };
            if !members.insert((type_name, id.to_string())) {
                return Err(format!("duplicate service trait member {id}"));
            }
        }
        Ok(Self {
            attrs: t.attrs,
            methods,
            owner: None,
            default_name: t.ident.to_string(),
        })
    }
}

// Mirror SDK 30.1 syn_ext::unpack_result before import resolution:
// Reply<T,E> may be a renamed Result, yet the macro sees only Reply.
pub(super) fn result(sig: &syn::Signature) -> bool {
    let syn::ReturnType::Type(_, ty) = &sig.output else {
        return false;
    };
    let syn::Type::Path(p) = &**ty else {
        return false;
    };
    let last = p.path.segments.last().unwrap();
    last.ident.unraw() == "Result"
        && matches!(&last.arguments, syn::PathArguments::AngleBracketed(g)
            if g.args.len() == 2 && g.args.iter().all(|a| matches!(a, syn::GenericArgument::Type(_))))
}

pub(super) struct Options {
    pub name: Option<syn::LitStr>,
    pub extension: bool,
    pub crate_path: Option<syn::Path>,
}

// Both the module index and the signature pass must see the same metadata.
// SDK 30.1 uses darling's bool and Path decoders for these fields.
pub(super) fn options(attr: &Attribute) -> syn::Result<Options> {
    let tag = &attr.path().segments.last().unwrap().ident;
    let mut name = None;
    let mut extension = None;
    let mut crate_path = None;
    if matches!(attr.meta, syn::Meta::List(_)) {
        attr.parse_nested_meta(|item| {
            if item.path.is_ident("name") && name.is_none() {
                let literal: syn::LitStr = item.value()?.parse()?;
                if syn::parse_str::<Ident>(&literal.value()).is_err() {
                    return Err(item.error("invalid client name"));
                }
                name = Some(literal);
            } else if item.path.is_ident("impl_only") && extension.is_none() {
                extension = Some(specs::boolean(&item)?);
            } else if tag == "contractclient"
                && item.path.is_ident("crate_path")
                && crate_path.is_none()
            {
                crate_path = Some(specs::path(&item)?);
            } else {
                return Err(item.error(format!(
                    "expected #[{tag}(name = \"Api\")] or a supported SDK option"
                )));
            }
            Ok(())
        })?;
    }
    if name.is_none() && (tag == "contractargs" || extension.is_some() || crate_path.is_some()) {
        return Err(syn::Error::new(
            attr.span(),
            format!("give #[{tag}] a name"),
        ));
    }
    Ok(Options {
        name,
        extension: extension.unwrap_or(false),
        crate_path,
    })
}

#[derive(Default)]
pub(super) struct Index {
    owners: BTreeSet<(String, String)>,
    spec_owners: BTreeSet<String>,
    extensions: BTreeSet<(String, String)>,
}

impl Index {
    pub fn record(&mut self, tag: &str, name: &str, extension: bool) {
        let entries = if extension {
            &mut self.extensions
        } else {
            &mut self.owners
        };
        entries.insert((tag.to_owned(), name.to_owned()));
    }

    pub fn spec_owner(&mut self, owner: String) {
        self.spec_owners.insert(owner);
    }

    pub fn validate(self, defs: &Defs) -> Res<()> {
        for (tag, owner) in &self.owners {
            if tag == "contractspecfn"
                && !self.spec_owners.contains(owner)
                && !defs.contracts.contains(owner)
                && !defs.types.contains_key(owner)
            {
                return Err(format!("unknown contractspecfn type {owner}"));
            }
        }
        for (tag, name) in self.extensions {
            let client = tag == "contractclient";
            let suffix = if client { "Client" } else { "Args" };
            let generated = name
                .strip_suffix(suffix)
                .is_some_and(|s| defs.contracts.contains(s));
            if !generated && !self.owners.contains(&(tag.clone(), name.clone())) {
                return Err(format!(
                    "#[{tag}(impl_only = true)] requires an existing {tag} type {name}"
                ));
            }
        }
        // Every SDK client has a constructor and a second Rust method
        // named try_<method>, even when it has no impl_only extensions.
        for id in defs.clients.keys() {
            let (client, method) = id.rsplit_once("::").unwrap();
            if method == "new"
                || defs
                    .clients
                    .contains_key(&format!("{client}::try_{method}"))
            {
                return Err(format!("duplicate generated client method for {id}"));
            }
        }
        Ok(())
    }
}

pub(super) fn insert(
    entries: &mut BTreeMap<String, Signature>,
    method: String,
    sig: Signature,
) -> Res<()> {
    if entries.insert(method.clone(), sig).is_some() {
        return Err(format!("duplicate generated method {method}"));
    }
    Ok(())
}
