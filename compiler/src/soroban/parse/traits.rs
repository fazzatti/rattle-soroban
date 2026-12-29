//! Resolve local static trait methods before type checking. An inherited
//! method is callable through Self, but only #[contractimpl(contracttrait)]
//! gives an inherited default an SDK export.
use super::*;
use quote::ToTokens;
use syn::visit_mut::VisitMut;

pub(super) mod associated;
mod constants;
mod extensions;
mod local;

pub(super) struct Target {
    pub ident: Ident,
    pub generics: syn::Generics,
    pub owner_args: Option<Box<syn::AngleBracketedGenericArguments>>,
    pub service: Option<services::Declaration>,
}

pub(super) struct Local {
    pub trait_name: Option<String>,
    pub extension: bool,
    pub params: syn::Generics,
    pub types: associated::Types,
}

#[derive(Default)]
pub(super) struct Traits {
    definitions: BTreeMap<String, Definition>,
    generated: BTreeMap<String, (specs::Names, Vec<Vec<Attribute>>)>,
    implementations: Vec<Implementation>,
    pub(super) accounts: Vec<Account>,
}

// Compare the actual callback before its payload is erased to BytesN<32>.
// Its concrete associated types can use aliases declared after the impl.
pub(super) struct Account {
    pub(super) actual: syn::Signature,
    pub(super) signature: syn::Type,
    pub(super) error: syn::Type,
}

impl Account {
    fn validate(self, aliases: &associated::Types) -> syn::Result<()> {
        let Self {
            mut actual,
            signature,
            error,
        } = self;
        let mut expected: syn::Signature = syn::parse_quote! {
            fn __check_auth(env: Env, payload: Hash<32>, sig: #signature, contexts: Vec<Context>)
        };
        let output = std::mem::replace(&mut actual.output, syn::ReturnType::Default);
        let fail = |message| syn::Error::new(actual.ident.span(), message);
        if !associated::through_aliases(aliases, &expected, &actual)? {
            return Err(fail("invalid CustomAccountInterface argument types"));
        }
        if matches!(output, syn::ReturnType::Default) {
            return Err(fail("__check_auth must return Result<(), Self::Error>"));
        }
        actual.output = output;
        expected.output = syn::parse_quote!(-> Result<(), #error>);
        if !associated::through_aliases(aliases, &expected, &actual)? {
            return Err(fail("__check_auth result must use the declared Error type"));
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Definition {
    id: Ident,
    sdk: bool,
    types: BTreeSet<String>,
    constants: Vec<syn::TraitItemConst>,
    results: BTreeSet<String>,
    methods: Vec<(syn::Signature, Option<Body>)>,
}

struct Implementation {
    name: Ident,
    owner: Target,
    exports: bool,
    defaults: bool,
    types: associated::Types,
    constants: constants::Overrides,
    methods: Vec<Body>,
}

impl Traits {
    pub fn declaration(
        &mut self,
        input: ParseStream,
        scope: &mut modules::Scope,
    ) -> syn::Result<()> {
        let mut attrs = input.call(Attribute::parse_outer)?;
        scope.attributes(&mut attrs)?;
        let sdk = attribute(&attrs)? == "contracttrait";
        input.parse::<Visibility>()?;
        input.parse::<Token![trait]>()?;
        let mut id = input.parse::<Ident>()?;
        let generated = attrs
            .iter()
            .find(|a| a.path().is_ident("contracttrait"))
            .map(|a| scope.trait_names(a, &id))
            .transpose()?;
        let mut method_attrs = Vec::new();
        scope.rename(&mut id);
        let content;
        braced!(content in input);
        let mut methods = Vec::new();
        let mut types = BTreeSet::new();
        let mut constants = Vec::new();
        let mut results = BTreeSet::new();
        let mut seen = BTreeSet::new();
        while !content.is_empty() {
            let look = content.fork();
            let attrs = look.call(Attribute::parse_outer)?;
            if look.peek(Token![type]) {
                associated::declaration(&content, sdk, &mut types)?;
                continue;
            }
            if sdk && look.peek(Token![const]) && look.peek2(Ident) {
                constants.push(constants::declaration(&content, scope, &mut seen)?);
                continue;
            }
            let mut sig = look.parse::<syn::Signature>()?;
            let result = services::result(&sig);
            scope.visit_signature_mut(&mut sig);
            if result {
                results.insert(sig.ident.to_string());
            }
            if !attribute(&attrs)?.is_empty()
                || (sdk && sig.receiver().is_some())
                || !seen.insert(sig.ident.to_string())
                || !concrete(&sig)
            {
                return Err(content.error("expected unique concrete static trait methods"));
            }
            let body = if look.peek(Token![;]) {
                content.call(Attribute::parse_outer)?;
                content.parse::<syn::Signature>()?;
                content.parse::<Token![;]>()?;
                None
            } else {
                let mut body = contract::function(&content, Some(&id), false)?;
                scope.body(&mut body)?;
                Some(body)
            };
            method_attrs.push(attrs);
            methods.push((sig, body));
        }
        if let Some(names) = generated {
            self.generated.insert(id.to_string(), (names, method_attrs));
        }
        if self
            .definitions
            .insert(
                id.to_string(),
                Definition {
                    id,
                    sdk,
                    types,
                    constants,
                    results,
                    methods,
                },
            )
            .is_some()
        {
            return Err(input.error("duplicate trait declaration"));
        }
        Ok(())
    }

    pub fn implementation(
        &mut self,
        name: Ident,
        owner: Target,
        exports: bool,
        defaults: bool,
        block: ParseStream,
        scope: &mut modules::Scope,
    ) -> syn::Result<associated::Types> {
        let mut methods = Vec::new();
        let mut types = BTreeMap::new();
        let mut constants = BTreeMap::new();
        let sdk = exports || owner.service.is_some();
        while !block.is_empty() {
            let look = block.fork();
            look.call(Attribute::parse_outer)?;
            if look.peek(Token![type]) {
                associated::implementation(block, scope, &owner, sdk, &mut types)?;
                continue;
            }
            if owner.generics.params.is_empty() && look.peek(Token![const]) && look.peek2(Ident) {
                constants::implementation(block, scope, &mut constants)?;
                continue;
            }
            let mut body = contract::function(block, Some(&owner.ident), false)?;
            if body.public || body.view || !concrete(&body.sig) {
                return Err(block.error("trait implementations require fn without pub or #[view]"));
            }
            body.public = exports;
            // Generic owner parameters shadow imports in the method.
            body.sig.generics = owner.generics.clone();
            scope.body(&mut body)?;
            body.sig.generics = Default::default();
            methods.push(body);
        }
        if sdk {
            associated::sdk_types(&mut types, &mut methods)?;
        }
        self.implementations.push(Implementation {
            name,
            owner,
            exports,
            defaults,
            types: types.clone(),
            constants,
            methods,
        });
        Ok(types)
    }

    pub fn resolve(self, items: &mut Vec<Item>) -> syn::Result<()> {
        // Clients, argument builders and raw spec getters belong to the
        // declaration. An implementation may override its docs and defaults.
        for (id, (names, attrs)) in self.generated {
            let def = &self.definitions[&id];
            let name = &def.id;
            let specs::Names {
                client,
                args,
                spec,
                export,
                ..
            } = names;
            let methods = def
                .methods
                .iter()
                .zip(attrs)
                .map(|((sig, _), attrs)| quote::quote!(#(#attrs)* #sig;));
            let declaration = syn::parse_quote! {
                #[contractclient(name=#client)]
                #[contractargs(name=#args)]
                #[contractspecfn(name=#spec, export=#export)]
                trait #name { #(#methods)* }
            };
            items.push(Item::SpecOwner(spec));
            items.push(Item::Trait(declaration, def.results.clone()));
        }
        let records = local::records(items);
        let extensions = extensions::Index::resolve(items, &records, &self.definitions);
        let aliases: associated::Types = items
            .iter()
            .filter_map(|item| match item {
                Item::Alias(t) if t.generics.params.is_empty() => {
                    Some((t.ident.to_string(), *t.ty.clone()))
                }
                _ => None,
            })
            .collect();
        for account in self.accounts {
            account.validate(&aliases)?;
        }
        let mut used = BTreeSet::new();
        let mut contracts = BTreeSet::new();
        let mut bindings = constants::Bindings::default();
        for implementation in self.implementations {
            let Implementation {
                name,
                mut owner,
                exports,
                defaults,
                types,
                constants,
                mut methods,
            } = implementation;
            let value = !exports && records.contains(&owner.ident.to_string());
            used.insert(name.to_string());
            let definition = if value {
                self.definitions
                    .get(&name.to_string())
                    .filter(|d| !d.sdk)
                    .cloned()
                    .or_else(|| extensions.for_owner(&name, &owner.ident, &methods))
            } else if self.definitions.contains_key(&name.to_string())
                && !contracts.insert(name.to_string())
            {
                None
            } else if let Some(def) = self.definitions.get(&name.to_string()) {
                Some(def.clone())
            } else {
                service(items, &name)?.or_else(|| token(&name))
            };
            let Some(def) = definition else {
                return Err(syn::Error::new(
                    name.span(),
                    format!("expected one local declaration and implementation of trait {name}"),
                ));
            };
            if defaults && !def.sdk {
                return Err(syn::Error::new(
                    name.span(),
                    "default exports require #[contracttrait] on the trait",
                ));
            }
            let mut projections =
                associated::Projections::for_owner(&name, value || exports, &def.types, types)?;
            bindings.bind(
                &def,
                &owner.ident,
                constants,
                &aliases,
                &mut projections,
                items,
            )?;
            for (mut sig, inherited) in def.methods {
                projections.visit_signature_mut(&mut sig);
                let id = &sig.ident;
                let mut body = if let Some(i) = methods.iter().position(|m| m.sig.ident == *id) {
                    let mut method = methods.remove(i);
                    projections.body(&mut method);
                    let matches = if value {
                        local::compatible(&sig, &method.sig, &owner)?
                    } else {
                        matches_signature(&sig, &method.sig)
                            || associated::through_aliases(&aliases, &sig, &method.sig)?
                    };
                    if !matches {
                        return Err(syn::Error::new(
                            method.sig.ident.span(),
                            format!("method does not match {name}::{id}"),
                        ));
                    }
                    method.public = exports;
                    // HasFnsItem sees all explicit trait impl methods,
                    // including those that lack a pub keyword. Inherited
                    // defaults are absent from the annotated source.
                    if let Some(service) = &mut owner.service {
                        service.push(&method);
                    }
                    method
                } else if let Some(mut inherited) = inherited {
                    projections.body(&mut inherited);
                    bindings.inherited(items.len(), &name);
                    inherited.associated = Some(owner.ident.to_string());
                    inherited.public = defaults;
                    inherited
                } else {
                    return Err(syn::Error::new(
                        name.span(),
                        format!("missing required method {name}::{id}"),
                    ));
                };
                if value {
                    body.inherent = true;
                    body.trait_name = Some(name.to_string());
                    receivers::attach(&mut body, &owner.generics);
                    body.owner_args = owner.owner_args.clone();
                }
                items.push(Item::Function(Box::new(body)));
            }
            if let Some(method) = methods.first() {
                return Err(syn::Error::new(
                    method.sig.ident.span(),
                    format!("duplicate or unknown method in impl {name}"),
                ));
            }
            if let Some(service) = owner.service {
                items.push(Item::Service(service));
            }
        }
        if let Some(def) = self
            .definitions
            .into_values()
            .find(|d| !d.sdk && !used.contains(&d.id.to_string()))
        {
            return Err(syn::Error::new(
                def.id.span(),
                "expected #[contractclient], #[contractinterface] with unique concrete static methods or a local trait implementation",
            ));
        }
        bindings.resolve(items)
    }
}

// A client trait remains a real Rust trait. It can be imported from a
// shared crate and implemented by the callee. services() checks that the
// same declaration also consists of valid SDK client signatures.
fn service(items: &[Item], name: &Ident) -> syn::Result<Option<Definition>> {
    let Some(declaration) = items.iter().find_map(|item| match item {
        Item::Trait(t, _)
            if t.ident == *name
                && t.attrs.iter().any(|a| {
                    a.path().is_ident("contractclient") || a.path().is_ident("contractargs")
                }) =>
        {
            Some(t)
        }
        _ => None,
    }) else {
        return Ok(None);
    };
    let mut types = BTreeSet::new();
    let mut constants = Vec::new();
    let mut methods = vec![];
    for item in &declaration.items {
        match item {
            syn::TraitItem::Fn(f) => {
                let inherited = f
                    .default
                    .clone()
                    .map(|block| contract::local_method(&f.attrs, f.sig.clone(), block));
                methods.push((f.sig.clone(), inherited));
            }
            syn::TraitItem::Type(t) => {
                types.insert(t.ident.to_string());
            }
            syn::TraitItem::Const(c) => constants.push(c.clone()),
            _ => {}
        }
    }
    Ok(Some(Definition {
        id: name.clone(),
        sdk: false,
        types,
        constants,
        results: BTreeSet::new(),
        methods,
    }))
}

fn token(name: &Ident) -> Option<Definition> {
    if name != "TokenInterface" && name != "StellarAssetInterface" {
        return None;
    }
    // The embedded table contains only declarations. Parse that exact
    // grammar so adding a body or another item cannot silently drop it.
    use syn::parse::Parser;
    let declarations = |input: ParseStream| {
        let mut entries = Vec::new();
        while !input.is_empty() {
            input.parse::<Token![pub]>()?;
            input.parse::<Token![trait]>()?;
            let id = input.parse::<Ident>()?;
            let inner;
            braced!(inner in input);
            let mut methods = vec![];
            while !inner.is_empty() {
                methods.push((inner.parse::<syn::Signature>()?, None));
                inner.parse::<Token![;]>()?;
            }
            entries.push(Definition {
                id,
                sdk: true,
                types: BTreeSet::new(),
                constants: vec![],
                results: BTreeSet::new(),
                methods,
            });
        }
        Ok(entries)
    };
    declarations
        .parse_str(include_str!("../stdlib/token.rt"))
        .expect("invalid built-in token declarations")
        .into_iter()
        .find(|t| t.id == *name)
}

fn concrete(sig: &syn::Signature) -> bool {
    sig.generics.params.is_empty()
        && sig.generics.where_clause.is_none()
        && sig.constness.is_none()
        && sig.asyncness.is_none()
        && sig.unsafety.is_none()
        && sig.abi.is_none()
        && sig.variadic.is_none()
}

// A method may rename its arguments. Keep the reference syntax and the
// entire type, including the implicit environment, until after this check.
fn matches_signature(declaration: &syn::Signature, implementation: &syn::Signature) -> bool {
    let output = |sig: &syn::Signature| match &sig.output {
        syn::ReturnType::Default => "()".to_owned(),
        syn::ReturnType::Type(_, ty) => ty.to_token_stream().to_string(),
    };
    declaration.inputs.len() == implementation.inputs.len()
        && declaration
            .inputs
            .iter()
            .zip(&implementation.inputs)
            .all(|(a, b)| {
                matches!((a,b),(syn::FnArg::Typed(left),syn::FnArg::Typed(right))
                if left.ty.to_token_stream().to_string()==right.ty.to_token_stream().to_string())
            })
        && output(declaration) == output(implementation)
}
