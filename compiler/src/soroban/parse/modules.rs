//! A file can carry several ordinary Rust modules. Index the scopes before
//! resolving paths, so order does not matter. No paths here are filenames.
use super::*;
use proc_macro2::TokenTree;
use syn::ext::IdentExt;
use syn::visit_mut::{self, VisitMut};

type Path = Vec<String>;

struct Search {
    left: usize,
    resolving: BTreeSet<(Path, usize)>,
}

// Only public SDK namespaces with supported guest declarations may
// supply a glob. testutils and the SDK's internal modules are excluded.
fn sdk_module(path: &[String]) -> bool {
    match path {
        [] => true,
        [module] => matches!(
            module.as_str(),
            "auth"
                | "crypto"
                | "events"
                | "storage"
                | "data"
                | "executable_refs"
                | "logs"
                | "ledger"
                | "deploy"
                | "custom_account"
                | "token"
                | "iter"
                | "prng"
                | "address_payload"
                | "unwrap"
                | "xdr"
        ),
        [module, child] => matches!(
            (module.as_str(), child.as_str()),
            ("xdr", "int128_helpers" | "r#const") | ("crypto", "bls12_381" | "bn254")
        ),
        _ => false,
    }
}

fn sdk_glob(mut owner: Path, part: &str) -> Option<(Target, usize)> {
    owner.push(part.to_owned());
    if !sdk_module(&owner) && !contract::sdk_import(&owner) {
        return None;
    }
    Some((Target::Sdk(owner), 1))
}

// Re-exports of the same declaration are not ambiguous. Keep genuinely
// different declarations (e.g. xdr::Duration and Duration) distinct.
fn canonical_glob(path: &mut Path) {
    match path.as_slice() {
        [module, id]
            if (module == "auth"
                && matches!(id.as_str(), "ContractExecutable" | "ContractExecutableRef"))
                || (module == "events" && matches!(id.as_str(), "Event" | "Topics")) =>
        {
            path.remove(0);
        }
        [module, child, _] if module == "xdr" && child == "r#const" => {
            path.remove(1);
        }
        _ => {}
    }
}

#[derive(Default)]
struct Module {
    // Only helpers and constants get private compiler names. Data, events,
    // and exports keep their exact public SDK names.
    names: BTreeMap<String, String>,
    imports: BTreeMap<String, Path>,
    globs: Vec<Path>,
}

struct Declaration {
    path: Path,
    id: Option<String>,
    attrs: Vec<Attribute>,
}

#[derive(Default)]
pub(super) struct Layout {
    modules: BTreeMap<Path, Module>,
    variants: BTreeMap<String, BTreeSet<String>>,
    sizes: BTreeMap<String, u32>,
    pub auth_types: std::cell::RefCell<BTreeSet<String>>,
    pub origins: schema::Origins,
    pub token_types: std::cell::RefCell<BTreeSet<String>>,
    sdk_executable: std::cell::Cell<bool>,
    executable_lookup: std::cell::Cell<bool>,
}

#[derive(Clone, PartialEq)]
enum Target {
    Module(Path),
    Item(String),
    Variant(String),
    Core(&'static str),
    Sdk(Path),
    Token(Path),
}

fn imports(tree: &syn::UseTree, path: &mut Path, module: &mut Module) -> syn::Result<()> {
    use syn::UseTree::*;
    let (id, alias) = match tree {
        Group(g) => {
            for t in &g.items {
                imports(t, path, module)?;
            }
            return Ok(());
        }
        Path(p) => {
            path.push(p.ident.to_string());
            imports(&p.tree, path, module)?;
            path.pop();
            return Ok(());
        }
        Glob(g) => {
            if path.is_empty() {
                return Err(syn::Error::new(
                    g.span(),
                    "glob imports need a source module",
                ));
            }
            module.globs.push(path.clone());
            return Ok(());
        }
        Name(n) => (&n.ident, None),
        Rename(r) => (&r.ident, Some(&r.rename)),
    };
    let mut dest = path.clone();
    if id != "self" || dest.is_empty() {
        dest.push(id.to_string());
    }
    let key = alias
        .map(ToString::to_string)
        .unwrap_or_else(|| dest.last().unwrap().clone());
    if module.imports.insert(key.clone(), dest).is_some() {
        return Err(syn::Error::new(
            id.span(),
            format!("duplicate import {key}"),
        ));
    }
    Ok(())
}

// Generated clients and argument builders occupy ordinary module paths
// even though their declarations are attribute arguments, not Rust items.
fn generated(a: &Attribute) -> Option<services::Options> {
    let id = &a.path().segments.last()?.ident;
    if id != "contractargs" && id != "contractclient" {
        return None;
    }
    // The second pass reports any malformed options. impl_only is a
    // reference to an owner and must never shadow an import here.
    services::options(a).ok()
}

impl Layout {
    pub(super) fn needs_executable(&self, items: &[Item]) -> bool {
        self.sdk_executable.get()
            || (self.executable_lookup.get()
                && items.iter().any(|i| matches!(i, Item::Impl(_, None)))
                && !self
                    .modules
                    .values()
                    .any(|m| m.names.contains_key("Executable")))
    }

    // SDK attributes run before macro_rules! calls in their member lists.
    // Check those calls in the original Rust input using the resolved
    // attribute paths. Macros generating an entire impl, methods in plain
    // impls and calls within method bodies remain valid.
    pub(super) fn check_item_macros(&self, path: Path, items: Vec<syn::Item>) -> syn::Result<()> {
        let mut scope = self.scope(path);
        for item in items {
            let (mut attrs, tag, call) = match item {
                // Indexing has already rejected any external module. Only
                // inline modules have members to inspect in this pass.
                syn::Item::Mod(syn::ItemMod {
                    ident,
                    content: Some((_, items)),
                    ..
                }) => {
                    let mut child = scope.path.clone();
                    child.push(ident.to_string());
                    self.check_item_macros(child, items)?;
                    continue;
                }
                syn::Item::Impl(i) => (
                    i.attrs,
                    "contractimpl",
                    i.items.iter().find_map(|item| {
                        if let syn::ImplItem::Macro(m) = item {
                            Some(m.mac.path.span())
                        } else {
                            None
                        }
                    }),
                ),
                syn::Item::Trait(t) => (
                    t.attrs,
                    "contracttrait",
                    t.items.iter().find_map(|item| {
                        if let syn::TraitItem::Macro(m) = item {
                            Some(m.mac.path.span())
                        } else {
                            None
                        }
                    }),
                ),
                _ => continue,
            };
            if let Some(span) = call {
                scope.attributes(&mut attrs)?;
                if attrs.iter().any(|a| a.path().is_ident(tag)) {
                    return Err(syn::Error::new(span, format!(
                        "macro invocations are not supported in #[{tag}] member lists. Write the items directly or generate the entire declaration"
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn index(input: ParseStream) -> syn::Result<Self> {
        let mut layout = Self::default();
        let mut declarations = Vec::new();
        layout.scan(&input.fork(), vec![], &mut declarations)?;
        // Attribute macros can themselves be imported or re-exported.
        // Resolve their paths after scanning every use, but before
        // validating imports of the types they produce.
        for (index, mut d) in declarations.into_iter().enumerate() {
            layout.scope(d.path.clone()).attributes(&mut d.attrs)?;
            let module = layout.modules.get_mut(&d.path).unwrap();
            for attr in &d.attrs {
                if let Some(id) =
                    d.id.as_ref()
                        .filter(|_| attr.path().is_ident("contracttrait"))
                {
                    let names = specs::names(attr, id)?;
                    for id in [names.args, names.client, names.spec] {
                        let dest = if d.path.is_empty() {
                            id.clone()
                        } else {
                            format!("__m{index}_g{}", module.names.len())
                        };
                        if module.names.insert(id.clone(), dest).is_some() {
                            return Err(syn::Error::new(
                                attr.span(),
                                format!("duplicate generated trait type {id}"),
                            ));
                        }
                    }
                }
                if let Some(id) = d.id.as_ref().filter(|_| attr.path().is_ident("contract")) {
                    for suffix in ["Args", "Client"] {
                        let dest = format!("{}{suffix}", module.names[id]);
                        module
                            .names
                            .entry(format!("{}{suffix}", id.trim_start_matches("r#")))
                            .or_insert(dest);
                    }
                }
                if let Some(options) = generated(attr).filter(|o| !o.extension) {
                    let Some(name) = options.name else { continue };
                    let dest = if d.path.is_empty() {
                        name.value()
                    } else {
                        format!("__m{index}_g{}", module.names.len())
                    };
                    module.names.insert(name.value(), dest);
                }
            }
        }
        for (scope, module) in &layout.modules {
            for (key, path) in &module.imports {
                let target = layout.resolve(scope, path, 0)?;
                if module.names.contains_key(key) {
                    return Err(input.error(format!("duplicate local or imported name {key}")));
                }
                match target {
                    Some((Target::Sdk(mut sdk), used)) => {
                        sdk.extend_from_slice(&path[used..]);
                        if !sdk_module(&sdk) && !contract::sdk_import(&sdk) {
                            return Err(bad_import(input, path));
                        }
                    }
                    Some((Target::Token(mut api), used)) => {
                        api.extend_from_slice(&path[used..]);
                        if !api.is_empty()
                            && api != ["metadata"]
                            && api != ["events"]
                            && token_item(&api).is_none()
                        {
                            return Err(bad_import(input, path));
                        }
                    }
                    Some((Target::Item(owner), used))
                        if layout.variant(&owner, &path[used..]).is_some() => {}
                    Some((_, used)) if used == path.len() => {}
                    _ => return Err(bad_import(input, path)),
                }
            }
            for path in &module.globs {
                match layout.resolve(scope, path, 0)? {
                    Some((Target::Module(_), n)) if n == path.len() => {}
                    Some((Target::Item(owner), n))
                        if n == path.len() && layout.variants.contains_key(&owner) => {}
                    Some((Target::Sdk(mut sdk), n)) => {
                        sdk.extend_from_slice(&path[n..]);
                        if !sdk_module(&sdk) {
                            return Err(bad_import(input, path));
                        }
                    }
                    _ => return Err(bad_import(input, path)),
                }
            }
        }
        Ok(layout)
    }

    // The grammar inside a function includes proof clauses, so an ordinary
    // syn::File cannot perform this pass. Groups keep bodies and attributes
    // opaque. The second pass parses and validates every original token.
    fn scan(
        &mut self,
        input: ParseStream,
        scope: Path,
        declarations: &mut Vec<Declaration>,
    ) -> syn::Result<()> {
        if crate_name::dependency(&scope) {
            let mut attrs = input.call(Attribute::parse_inner)?;
            if let Some(name) = crate_name::take(&mut attrs)? {
                self.origins.dependencies.insert(scope[0].clone(), name);
            }
        }
        let mut module = Module::default();
        let mut children = Vec::new();
        let index = self.modules.len();
        while !input.is_empty() {
            if input.peek(Token![#]) && !input.peek2(Token![!]) {
                let attrs = input.call(Attribute::parse_outer)?;
                let item = input.fork();
                item.parse::<Visibility>()?;
                if item.peek(Token![struct]) || item.peek(Token![trait]) {
                    item.parse::<TokenTree>()?;
                    declarations.push(Declaration {
                        path: scope.clone(),
                        id: Some(item.parse::<Ident>()?.to_string()),
                        attrs,
                    });
                } else if item.peek(Token![impl]) {
                    // Only the attributes can introduce new module names.
                    declarations.push(Declaration {
                        path: scope.clone(),
                        id: None,
                        attrs,
                    });
                }
            } else if input.peek(Token![use]) {
                let item = input.parse::<syn::ItemUse>()?;
                imports(&item.tree, &mut Vec::new(), &mut module)?;
            } else if input.peek(Token![mod]) {
                input.parse::<Token![mod]>()?;
                let id = input.parse::<Ident>()?;
                if !input.peek(syn::token::Brace) || scope.len() >= 32 {
                    return Err(input.error(
                        "inline modules up to 32 levels deep here, or migrate the Rust crate first",
                    ));
                }
                let body;
                braced!(body in input);
                let mut path = scope.clone();
                path.push(id.to_string());
                children.push((path, body.parse::<proc_macro2::TokenStream>()?));
            } else {
                let token = input.parse::<TokenTree>()?;
                if let TokenTree::Ident(kind) = token {
                    if input.peek(Token![!]) {
                        solidity::index(input, &mut module.names)?;
                    }
                    let private = kind == "fn" || kind == "const" || kind == "trait";
                    if input.peek(Ident)
                        && (private
                            || matches!(
                                &*kind.to_string(),
                                "struct" | "enum" | "trait" | "type" | "static"
                            ))
                    {
                        let id = input.parse::<Ident>()?;
                        if id.to_string().starts_with("r#")
                            && kind != "struct"
                            && kind != "enum"
                            && !(kind == "fn" && scope.is_empty())
                        {
                            return Err(syn::Error::new(
                                id.span(),
                                "expected a non-raw item identifier",
                            ));
                        }
                        let name = if !scope.is_empty() && private {
                            format!("__m{index}_{}", module.names.len())
                        } else {
                            id.unraw().to_string()
                        };
                        let id = id.to_string();
                        if kind == "struct" || kind == "enum" {
                            self.origins.paths.insert(name.clone(), scope.clone());
                        }
                        if kind == "const" && input.peek(Token![:]) {
                            let look = input.fork();
                            look.parse::<Token![:]>()?;
                            let ty: syn::Type = look.parse()?;
                            if matches!(ty,syn::Type::Path(p) if p.path.is_ident("usize"))
                                && look.peek(Token![=])
                            {
                                look.parse::<Token![=]>()?;
                                if let syn::Expr::Lit(syn::ExprLit {
                                    lit: syn::Lit::Int(n),
                                    ..
                                }) = look.parse()?
                                {
                                    if matches!(n.suffix(), "" | "usize") {
                                        self.sizes.insert(name.clone(), n.base10_parse()?);
                                    }
                                }
                            }
                        }
                        // Angle brackets are not token groups. Do not
                        // register a const parameter as a module item.
                        if input.peek(Token![<]) {
                            input.parse::<syn::Generics>()?;
                        }
                        if kind == "enum" && input.peek(syn::token::Brace) {
                            let body;
                            braced!(body in input);
                            let variants = body.parse_terminated(syn::Variant::parse, Token![,])?;
                            self.variants.insert(
                                name.clone(),
                                variants.iter().map(|v| v.ident.to_string()).collect(),
                            );
                        }
                        module.names.insert(id, name);
                    }
                }
            }
        }
        // In a pure SDK prelude the root glob supplies each public module
        // directly. Qualify once to avoid searching every permutation of
        // sibling globs. Mixed local/SDK imports still require full lookup.
        if module.globs.iter().any(|p| p == &["soroban_sdk"])
            && module.globs.iter().all(|p| {
                p[0] == "soroban_sdk"
                    || (sdk_module(p)
                        && !module.names.contains_key(&p[0])
                        && !module.imports.contains_key(&p[0])
                        && !children.iter().any(|(child, _)| child.last() == p.first()))
            })
        {
            for path in &mut module.globs {
                if path[0] != "soroban_sdk" {
                    path.insert(0, "soroban_sdk".to_owned());
                }
            }
        }
        if self.modules.insert(scope, module).is_some() {
            return Err(input.error("duplicate module"));
        }
        for (child, body) in children {
            use syn::parse::Parser;
            (|s: ParseStream| self.scan(s, child, declarations)).parse2(body)?;
        }
        Ok(())
    }

    // A variant import denotes the constructor, not its type. Preserve
    // the owning enum through aliases and chains of module re-exports.
    fn variant(&self, owner: &str, tail: &[String]) -> Option<Target> {
        let [name] = tail else { return None };
        self.variants
            .get(owner)?
            .contains(name)
            .then(|| Target::Variant(format!("{owner}::{name}")))
    }

    // Return the longest path prefix that denotes one declaration. A suffix
    // such as ::new, ::Variant or a turbofish belongs to the original type.
    fn resolve(
        &self,
        scope: &[String],
        parts: &[String],
        depth: usize,
    ) -> syn::Result<Option<(Target, usize)>> {
        self.lookup(
            scope,
            parts,
            depth,
            &mut Search {
                left: 4096,
                resolving: BTreeSet::new(),
            },
        )
    }

    // Depth alone cannot bound branching re-exports through overlapping
    // globs. Share a work budget for one lookup, including every branch.
    fn lookup(
        &self,
        scope: &[String],
        parts: &[String],
        depth: usize,
        search: &mut Search,
    ) -> syn::Result<Option<(Target, usize)>> {
        let error = |msg| syn::Error::new(proc_macro2::Span::call_site(), msg);
        if search.left == 0 {
            return Err(error("excessively complex glob imports"));
        }
        search.left -= 1;
        if depth > 48 {
            return Err(error("cyclic or excessively deep import"));
        }
        let mut at = scope.to_vec();
        let mut i = 0;
        match parts.first().map_or("", String::as_str) {
            "crate" => {
                at.clear();
                i += 1;
            }
            "self" => i += 1,
            "super" => {
                while parts.get(i).is_some_and(|x| x == "super") {
                    at.pop()
                        .ok_or_else(|| error("super outside the crate root"))?;
                    i += 1;
                }
            }
            "core" | "std" | "alloc" => {
                if let Some((path, n)) = core_path(parts) {
                    return Ok(Some((Target::Core(path), n)));
                }
            }
            "alloy_sol_types" => match parts.get(1).map(String::as_str) {
                Some("sol") => return Ok(Some((Target::Core("sol"), 2))),
                Some("SolValue") => return Ok(Some((Target::Core("SolValue"), 2))),
                _ => return Ok(None),
            },
            "num_integer" if parts.get(1).is_some_and(|p| p == "Roots") => {
                return Ok(Some((Target::Core("Roots"), 2)))
            }
            // Library names resolve like other explicitly imported paths.
            // No filesystem lookup and no executable Rust are involved.
            "rattle" if parts.get(1).is_some_and(|s| s == "proof") => {
                let family = match parts.get(2).map(String::as_str) {
                    Some("fungible") => "rattle::proof::fungible",
                    Some("grant") => "rattle::proof::grant",
                    Some("nft") => "rattle::proof::nft",
                    Some("vault") => "rattle::proof::vault",
                    Some("policy") => "rattle::proof::policy",
                    _ => return Err(error("unknown rattle::proof library")),
                };
                return Ok(Some((Target::Core(family), 3)));
            }
            "soroban_token_sdk" => return Ok(Some((Target::Token(vec![]), 1))),
            "soroban_sdk" => return Ok(Some((Target::Sdk(vec![]), 1))),
            _ => {}
        }
        while let Some(part) = parts.get(i) {
            let module = &self.modules[&at];
            if let Some(dest) = module.names.get(part) {
                return Ok(Some((Target::Item(dest.clone()), i + 1)));
            }
            let mut child = at.clone();
            child.push(part.clone());
            if self.modules.contains_key(&child) {
                at = child;
                i += 1;
                continue;
            }
            if let Some(path) = module.imports.get(part) {
                if path == parts && at == scope {
                    return Ok(None);
                }
                let Some((mut target, used)) = self.lookup(&at, path, depth + 1, search)? else {
                    return Ok(None);
                };
                if let Target::Module(path) = target {
                    at = path;
                    i += 1;
                    continue;
                }
                if let Target::Sdk(p) | Target::Token(p) = &mut target {
                    p.extend_from_slice(&path[used..]);
                }
                if let Target::Item(name) = &target {
                    if let Some(case) = self.variant(name, &path[used..]) {
                        target = case;
                    }
                }
                return Ok(Some((target, i + 1)));
            }
            let mut found = None;
            let mut service_glob = false;
            for (index, path) in module.globs.iter().enumerate() {
                // A path can itself come from another glob, as in
                // use soroban_sdk::*; use auth::*;. Do not search a glob
                // while resolving that same import's own source.
                let edge = (at.clone(), index);
                if !search.resolving.insert(edge.clone()) {
                    continue;
                }
                let source = self.lookup(&at, path, depth + 1, search)?;
                search.resolving.remove(&edge);
                let candidate = match source {
                    Some((Target::Module(other), _)) => {
                        self.lookup(&other, &parts[i..], depth + 1, search)?
                    }
                    Some((Target::Item(owner), _)) => {
                        self.variant(&owner, &parts[i..]).map(|target| (target, 1))
                    }
                    Some((Target::Sdk(mut sdk), n)) => {
                        sdk.extend_from_slice(&path[n..]);
                        service_glob |= matches!(sdk.as_slice(), [m, _] if m == "crypto");
                        sdk_glob(sdk, part)
                    }
                    _ => None,
                };
                if let Some(mut target) = candidate {
                    if let Target::Sdk(sdk) = &mut target.0 {
                        canonical_glob(sdk);
                    }
                    if found
                        .replace(target.clone())
                        .is_some_and(|prev| prev != target)
                    {
                        return Err(error("ambiguous glob import"));
                    }
                }
            }
            if depth == 0 && service_glob && found.is_none() && Wrapper::parse(part).is_some() {
                return Err(syn::Error::new(
                    proc_macro2::Span::call_site(),
                    format!("{part} is not exported by the imported SDK service"),
                ));
            }
            return Ok(found.map(|(t, used)| (t, i + used)));
        }
        Ok(Some((Target::Module(at), i)))
    }

    pub fn scope<'a>(&'a self, path: Path) -> Scope<'a> {
        Scope {
            layout: self,
            path,
            bindings: vec![],
            parameters: vec![],
            error: None,
        }
    }
}

// Resolve only known free functions, types and modules. Re-exports and
// aliases use the same canonical spelling as fully qualified calls.
fn core_path(parts: &[String]) -> Option<(&'static str, usize)> {
    let names: Vec<_> = parts.iter().map(String::as_str).collect();
    Some(match &names[..] {
        ["core" | "std", "num", "NonZero", ..] => ("NonZero", 3),
        ["core" | "std", "option", "Option", ..] => ("Option", 3),
        ["core" | "std", "result", "Result", ..] => ("Result", 3),
        ["core" | "std", "option"] => ("option", 2),
        ["core" | "std", "result"] => ("result", 2),
        ["core" | "std", "num", "Wrapping", ..] => ("Wrapping", 3),
        ["core" | "std", "num", "Saturating", ..] => ("Saturating", 3),
        ["core" | "std", "str", "FromStr", ..] => ("FromStr", 3),
        ["core" | "std", "primitive", name, ..] => (
            [
                "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128",
                "isize", "bool", "char",
            ]
            .into_iter()
            .find(|p| p == name)?,
            3,
        ),
        ["core" | "std", "convert", "From", ..] => ("From", 3),
        ["core" | "std", "convert", "Into", ..] => ("Into", 3),
        ["core" | "std", "convert", "TryFrom", ..] => ("TryFrom", 3),
        ["core" | "std", "convert", "TryInto", ..] => ("TryInto", 3),
        ["core" | "std", "convert", "Infallible", ..] => ("Infallible", 3),
        ["core" | "std", "borrow", "Borrow", ..] => ("Borrow", 3),
        ["core", "fmt", "Debug"] => ("core::fmt::Debug", 3),
        ["core" | "std", "char", "TryFromCharError", ..] => ("TryFromCharError", 3),
        ["core" | "std", "char", "CharTryFromError", ..] => ("CharTryFromError", 3),
        ["core" | "std", "num", "TryFromIntError", ..] => ("TryFromIntError", 3),
        ["core" | "std", "num", "ParseIntError", ..] => ("ParseIntError", 3),
        ["core" | "std", "str", "ParseBoolError", ..] => ("ParseBoolError", 3),
        ["core" | "std", "char", "ParseCharError", ..] => ("ParseCharError", 3),
        ["core" | "std", "num", "IntErrorKind", "Empty", ..] => ("IntErrorKind::Empty", 4),
        ["core" | "std", "num", "IntErrorKind", "InvalidDigit", ..] => {
            ("IntErrorKind::InvalidDigit", 4)
        }
        ["core" | "std", "num", "IntErrorKind", "PosOverflow", ..] => {
            ("IntErrorKind::PosOverflow", 4)
        }
        ["core" | "std", "num", "IntErrorKind", "NegOverflow", ..] => {
            ("IntErrorKind::NegOverflow", 4)
        }
        ["core" | "std", "num", "IntErrorKind", "Zero", ..] => ("IntErrorKind::Zero", 4),
        ["core" | "std", "num", "IntErrorKind", ..] => ("IntErrorKind", 3),
        ["core" | "std", "num", name, ..] => (Ty::nonzero_alias(name)?.0, 3),
        ["alloc", "collections", "btree_map", "Entry", "Occupied", ..] => {
            ("alloc::collections::btree_map::Entry::Occupied", 5)
        }
        ["alloc", "collections", "btree_map", "Entry", "Vacant", ..] => {
            ("alloc::collections::btree_map::Entry::Vacant", 5)
        }
        ["alloc", "collections", "btree_map", "Entry", ..] => {
            ("alloc::collections::btree_map::Entry", 4)
        }
        ["alloc", "collections", "binary_heap", "PeekMut", ..] => {
            ("alloc::collections::binary_heap::PeekMut", 4)
        }
        ["alloc", "collections", "btree_map", "BTreeMap", ..] => {
            ("alloc::collections::BTreeMap", 4)
        }
        ["alloc", "collections", "btree_set", "BTreeSet", ..] => {
            ("alloc::collections::BTreeSet", 4)
        }
        ["alloc", "collections", "vec_deque", "VecDeque", ..] => {
            ("alloc::collections::VecDeque", 4)
        }
        ["alloc", "collections", "VecDeque", ..] => ("alloc::collections::VecDeque", 3),
        ["alloc", "collections", "binary_heap", "BinaryHeap", ..] => {
            ("alloc::collections::BinaryHeap", 4)
        }
        ["alloc", "collections", "BinaryHeap", ..] => ("alloc::collections::BinaryHeap", 3),
        ["alloc", "collections", "linked_list", "LinkedList", ..] => {
            ("alloc::collections::LinkedList", 4)
        }
        ["alloc", "collections", "LinkedList", ..] => ("alloc::collections::LinkedList", 3),
        ["alloc", "collections", "BTreeMap", ..] => ("alloc::collections::BTreeMap", 3),
        ["alloc", "collections", "BTreeSet", ..] => ("alloc::collections::BTreeSet", 3),
        ["alloc", "boxed", "Box", ..] => ("alloc::boxed::Box", 3),
        ["alloc" | "std", "string", "String", ..] => ("alloc::string::String", 3),
        ["alloc" | "std", "string", "ToString", ..] => ("ToString", 3),
        ["alloc" | "std", "string", "FromUtf8Error", ..] => ("FromUtf8Error", 3),
        ["alloc" | "std", "string", "FromUtf16Error", ..] => ("FromUtf16Error", 3),
        ["alloc", "vec", "Vec", ..] => ("alloc::vec::Vec", 3),
        ["alloc", "vec", ..] => ("alloc::vec", 2),
        ["alloc", "format"] => ("alloc::format", 2),
        ["core", "slice", "GetDisjointMutError", "IndexOutOfBounds", ..] => {
            ("GetDisjointMutError::IndexOutOfBounds", 4)
        }
        ["core", "slice", "GetDisjointMutError", "OverlappingIndices", ..] => {
            ("GetDisjointMutError::OverlappingIndices", 4)
        }
        ["core", "slice", "GetDisjointMutError", ..] => ("GetDisjointMutError", 3),
        ["core" | "std", "ops", "Bound", "Included", ..] => ("Bound::Included", 4),
        ["core" | "std", "ops", "Bound", "Excluded", ..] => ("Bound::Excluded", 4),
        ["core" | "std", "ops", "Bound", "Unbounded", ..] => ("Bound::Unbounded", 4),
        ["core" | "std", "ops", "Bound", ..] => ("Bound", 3),
        ["core" | "std", "ops", "RangeBounds", ..] => ("RangeBounds", 3),
        ["core" | "std", "ops", "Range", ..] => ("Range", 3),
        ["core" | "std", "ops", "RangeFull", ..] => ("RangeFull", 3),
        ["core" | "std", "ops", "RangeFrom", ..] => ("RangeFrom", 3),
        ["core" | "std", "ops", "RangeTo", ..] => ("RangeTo", 3),
        ["core" | "std", "ops", "RangeToInclusive", ..] => ("RangeToInclusive", 3),
        ["core" | "std", "ops", "RangeInclusive", ..] => ("RangeInclusive", 3),
        ["core", "cmp", "Ordering", "Less", ..] => ("Ordering::Less", 4),
        ["core", "cmp", "Ordering", "Equal", ..] => ("Ordering::Equal", 4),
        ["core", "cmp", "Ordering", "Greater", ..] => ("Ordering::Greater", 4),
        ["core", "cmp", "Ordering", ..] => ("Ordering", 3),
        ["core", "cmp", "min", ..] => ("cmp::min", 3),
        ["core", "cmp", "max", ..] => ("cmp::max", 3),
        ["core", "mem", "MaybeUninit", ..] => ("MaybeUninit", 3),
        ["core", "mem", "replace", ..] => ("mem::replace", 3),
        ["core", "mem", "swap", ..] => ("mem::swap", 3),
        ["core", "mem", "take", ..] => ("mem::take", 3),
        ["core", "array", "from_fn", ..] => ("array::from_fn", 3),
        ["core", "pin", "Pin", ..] => ("Pin", 3),
        ["core" | "std", "any", "Any", ..] => ("__core_any_Any", 3),
        ["core", "cmp", ..] => ("cmp", 2),
        ["core", "mem", ..] => ("mem", 2),
        ["core", "array", ..] => ("array", 2),
        _ => return None,
    })
}

fn token_item(path: &[String]) -> Option<&str> {
    match path {
        [id] if id == "TokenUtils" => Some(id),
        [module, id]
            if module == "metadata" && matches!(id.as_str(), "Metadata" | "TokenMetadata") =>
        {
            Some(id)
        }
        [module, id]
            if module == "events"
                && matches!(
                    id.as_str(),
                    "Approve"
                        | "Transfer"
                        | "TransferWithAmountOnly"
                        | "Mint"
                        | "MintWithAmountOnly"
                        | "Clawback"
                        | "Burn"
                ) =>
        {
            Some(id)
        }
        _ => None,
    }
}

fn bad_import(input: ParseStream, path: &[String]) -> syn::Error {
    input.error(format!(
        "expected a function, a supported SDK or local import, found use {}",
        path.join("::")
    ))
}

pub(super) struct Scope<'a> {
    layout: &'a Layout,
    path: Path,
    error: Option<syn::Error>,
    bindings: Vec<String>,
    parameters: Vec<String>,
}

impl Scope<'_> {
    pub fn nested(&self) -> bool {
        !self.path.is_empty()
    }

    pub fn check(&mut self) -> syn::Result<()> {
        self.error.take().map_or(Ok(()), Err)
    }

    pub fn attributes(&mut self, attrs: &mut [Attribute]) -> syn::Result<()> {
        for a in attrs {
            self.visit_attribute_mut(a);
        }
        self.check()
    }

    pub fn ident(&mut self, input: ParseStream) -> syn::Result<Ident> {
        let mut p = input.call(syn::Path::parse_mod_style)?;
        self.visit_path_mut(&mut p);
        self.check()?;
        if p.segments.len() == 2
            && p.segments[0].ident == "token"
            && matches!(
                p.segments[1].ident.to_string().as_str(),
                "TokenInterface" | "StellarAssetInterface"
            )
        {
            return Ok(p.segments[1].ident.clone());
        }
        p.get_ident()
            .cloned()
            .ok_or_else(|| syn::Error::new(p.span(), "expected a local contract or trait"))
    }

    pub fn rename(&self, id: &mut Ident) {
        if let Some(name) = self.layout.modules[&self.path].names.get(&id.to_string()) {
            if id != name {
                *id = Ident::new(name, id.span());
            }
        }
    }

    fn sdk_path(&self, path: Option<syn::Path>, tag: &str) -> syn::Result<()> {
        if let Some(path) = path {
            let parts = path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect::<Vec<_>>();
            if !matches!(self.layout.resolve(&self.path, &parts, 0)?,
                Some((Target::Sdk(p), n)) if p.is_empty() && n == parts.len())
            {
                return Err(syn::Error::new(
                    path.span(),
                    format!("{tag} crate_path must resolve to soroban_sdk"),
                ));
            }
        }
        Ok(())
    }

    // Resolve declaration macro options in the same module as the macro
    // path. The SDK path affects expansion only. Keep event wire options
    // and the effective contracttrait flag for their normal validators.
    fn declaration_options(&self, attr: &mut Attribute) -> syn::Result<()> {
        use quote::quote;
        let syn::Meta::List(list) = &attr.meta else {
            return Ok(());
        };
        let tag = &list.path;
        // Otherwise leave the event grammar (including positional
        // prefixes and its diagnostics) entirely to event_options.
        let event = tag.is_ident("contractevent")
            && list
                .tokens
                .clone()
                .into_iter()
                .any(|token| matches!(token, TokenTree::Ident(id) if id == "crate_path"));
        let implementation = tag.is_ident("contractimpl");
        if !(event
            || implementation
            || tag.is_ident("contract")
            || tag.is_ident("contracttype")
            || tag.is_ident("contracterror"))
        {
            return Ok(());
        }
        let mut path = None;
        let mut inherit = None;
        let mut options = vec![];
        if !list.tokens.is_empty() {
            attr.parse_nested_meta(|item| {
                if item.path.is_ident("crate_path") && path.is_none() {
                    path = Some(specs::path(&item)?);
                } else if implementation && item.path.is_ident("contracttrait") && inherit.is_none()
                {
                    inherit = Some(specs::boolean(&item)?);
                } else if event && !item.path.is_ident("crate_path") {
                    let key = &item.path;
                    if item.input.peek(Token![=]) {
                        let arg: syn::Expr = item.value()?.parse()?;
                        options.push(quote!(#key = #arg));
                    } else {
                        options.push(quote!(#key));
                    }
                } else {
                    return Err(
                        item.error("unsupported Soroban attribute options or repeated setting")
                    );
                }
                Ok(())
            })?;
        }
        self.sdk_path(path, &tag.segments[0].ident.to_string())?;
        if inherit == Some(true) {
            options.push(quote!(contracttrait));
        }
        if options.is_empty() {
            attr.meta = syn::Meta::Path(tag.clone());
        } else {
            let mut normalized = list.clone();
            normalized.tokens = quote!(#(#options),*);
            attr.meta = syn::Meta::List(normalized);
        }
        Ok(())
    }

    pub(super) fn trait_names(&self, attr: &Attribute, id: &Ident) -> syn::Result<specs::Names> {
        let mut names = specs::names(attr, &id.to_string())?;
        self.sdk_path(names.path.take(), "contracttrait")?;
        let symbols = &self.layout.modules[&self.path].names;
        for name in [&mut names.client, &mut names.args, &mut names.spec] {
            *name = symbols[&*name].clone();
        }
        Ok(names)
    }

    pub(super) fn service_name(&self, attr: &mut Attribute) -> syn::Result<()> {
        if attr.path().is_ident("contractspecfn") {
            let spec = specs::spec(attr)?;
            self.sdk_path(spec.path, "contractspecfn")?;
            let parts: Vec<_> = spec.name.split("::").map(str::to_owned).collect();
            let Some((Target::Item(target), _)) = self
                .layout
                .resolve(&self.path, &parts, 0)?
                .filter(|(_, n)| *n == parts.len())
            else {
                return Err(syn::Error::new(
                    attr.span(),
                    format!("unknown contractspecfn type {}", spec.name),
                ));
            };
            let export = spec.export;
            *attr = syn::parse_quote!(#[contractspecfn(name = #target, export = #export)]);
            return Ok(());
        }
        let Some(options) = generated(attr) else {
            return Ok(());
        };
        self.sdk_path(options.crate_path, "contractclient")?;
        let Some(literal) = options.name else {
            return Ok(());
        };
        let id = literal.value();
        let extension = options.extension;
        let resolved = if extension {
            let Some((Target::Item(target), _)) =
                self.layout
                    .resolve(&self.path, std::slice::from_ref(&id), 0)?
            else {
                return Err(syn::Error::new(
                    literal.span(),
                    format!("unknown impl_only target {id}"),
                ));
            };
            target
        } else {
            self.layout.modules[&self.path]
                .names
                .get(&id)
                .cloned()
                .unwrap_or(id)
        };
        let tag = attr.path();
        *attr = syn::parse_quote!(#[#tag(name = #resolved, impl_only = #extension)]);
        Ok(())
    }

    pub fn associated_type(
        &mut self,
        params: &syn::Generics,
        ty: &mut syn::Type,
    ) -> syn::Result<()> {
        self.parameters = params.type_params().map(|t| t.ident.to_string()).collect();
        self.parameters
            .extend(params.const_params().map(|t| t.ident.to_string()));
        self.visit_type_mut(ty);
        self.parameters.clear();
        self.check()
    }

    pub fn body(&mut self, body: &mut Body) -> syn::Result<()> {
        if body.associated.is_none() && !body.public {
            self.rename(&mut body.sig.ident);
        }
        self.bindings.clear();
        // SDK 30 identifies the implicit host by the final identifier in
        // its source path. Renaming Env in an export turns it into an
        // ordinary parameter in Rust. A private helper may still use an alias.
        let env = |sig: &syn::Signature| {
            let syn::FnArg::Typed(first) = sig.inputs.first()? else {
                return None;
            };
            let ty = if let syn::Type::Reference(r) = &*first.ty {
                &*r.elem
            } else {
                &*first.ty
            };
            if let syn::Type::Path(t) = ty {
                Some(t.path.segments.last().unwrap().ident.clone())
            } else {
                None
            }
        };
        self.parameters = body
            .sig
            .generics
            .type_params()
            .map(|t| t.ident.to_string())
            .collect();
        for param in body.sig.generics.const_params() {
            self.parameters.push(param.ident.to_string());
            self.bindings.push(param.ident.to_string());
        }
        let original = env(&body.sig);
        self.visit_signature_mut(&mut body.sig);
        if body.public && env(&body.sig).is_some_and(|id| id == "Env") {
            if let Some(alias) = original.filter(|id| id != "Env") {
                return Err(syn::Error::new(
                    alias.span(),
                    "keep the name Env in SDK entry-point signatures",
                ));
            }
        }
        for (_, clauses) in &mut body.rules {
            for c in clauses {
                self.visit_expr_mut(c);
            }
        }
        self.visit_block_mut(&mut body.block);
        self.parameters.clear();
        self.bindings.clear();
        self.check()
    }

    // Resolve a literal usize in its original module. A const parameter
    // or local binding has priority over imported sizes and SDK constants.
    fn size(&self, path: &syn::Path) -> Option<u32> {
        if path
            .get_ident()
            .is_some_and(|id| self.bindings.iter().any(|s| id == s))
            || path.segments.iter().any(|s| !s.arguments.is_none())
        {
            return None;
        }
        let parts: Vec<_> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        let (target, used) = self.layout.resolve(&self.path, &parts, 0).ok()??;
        match target {
            Target::Item(name) if used == parts.len() => self.layout.sizes.get(&name).copied(),
            Target::Sdk(mut sdk) => {
                sdk.extend_from_slice(&parts[used..]);
                contract::sdk_size(&sdk)
            }
            _ => None,
        }
    }

    fn normalize(&self, path: &mut syn::Path) -> syn::Result<()> {
        if path
            .segments
            .first()
            .is_some_and(|p| self.parameters.iter().any(|id| p.ident == id))
        {
            return Ok(());
        }
        let parts: Vec<_> = path.segments.iter().map(|p| p.ident.to_string()).collect();
        let Some((target, mut n)) = self.layout.resolve(&self.path, &parts, 0)? else {
            return Ok(());
        };
        let name = match target {
            Target::Item(name) => name,
            Target::Core(qualified) => return qualify(path, n, qualified),
            Target::Variant(qualified) => return qualify(path, n, &qualified),
            Target::Module(_) => return Ok(()),
            Target::Token(mut api) => {
                while token_item(&api).is_none() && n < parts.len() && api.len() < 2 {
                    api.push(parts[n].clone());
                    n += 1;
                }
                let Some(id) = token_item(&api) else {
                    return Ok(());
                };
                let mut types = self.layout.token_types.borrow_mut();
                if matches!(id, "TokenUtils" | "Metadata") {
                    types.insert("TokenMetadata".to_owned());
                    format!("__token_{id}")
                } else {
                    types.insert(id.to_owned());
                    id.to_owned()
                }
            }
            Target::Sdk(mut sdk) => {
                if sdk.is_empty() {
                    let Some(item) = parts.get(n) else {
                        return Ok(());
                    };
                    sdk.push(item.clone());
                    n += 1;
                }
                // The spec resolver needs the actual owner. Preserve explicit
                // qualifiers, including when a contract shadows a wire type.
                if parts.last().unwrap().starts_with("spec_xdr") && parts[0] == "soroban_sdk" {
                    return Ok(());
                }
                if sdk_module(&sdk[..1]) {
                    while n < parts.len() && !contract::sdk_import(&sdk) && sdk.len() < 3 {
                        sdk.push(parts[n].clone());
                        n += 1;
                    }
                }
                if !contract::sdk_import(&sdk) {
                    return Ok(());
                }
                if let Some(qualified) = contract::sdk_alias(&sdk) {
                    return qualify(path, n, qualified);
                }
                if sdk_service(&sdk) {
                    return qualify(path, n, &format!("soroban_sdk::{}", sdk.join("::")));
                }
                // ContractExecutable and its reference are re-exported in
                // auth. Select the same declarations for either path. A
                // helper getter needs only its original owner, even when a
                // local type hides the SDK's short name.
                if matches!(sdk.as_slice(), [m, name] if m == "auth" && name != "CustomAccountInterface")
                    || matches!(
                        sdk[0].as_str(),
                        "ContractExecutable" | "ContractExecutableRef"
                    )
                {
                    if parts.last().unwrap() == "spec_xdr" {
                        return qualify(path, n, &format!("soroban_sdk::{}", sdk.join("::")));
                    }
                    self.layout
                        .auth_types
                        .borrow_mut()
                        .insert(sdk.last().unwrap().clone());
                }
                if sdk == ["Executable"] {
                    // A getter needs the original SDK qualifier, even
                    // through a renamed import next to a local Executable.
                    if parts.last().unwrap() == "spec_xdr" {
                        return qualify(path, n, "soroban_sdk::Executable");
                    }
                    self.layout.sdk_executable.set(true);
                }
                // An imported token client can be renamed beside a local
                // generated client whose Rust identifier is TokenClient.
                if matches!(sdk.as_slice(), [m, id] if m == "token" && matches!(
                    id.as_str(), "Client" | "TokenClient" | "StellarAssetClient"
                )) {
                    return qualify(path, n, &sdk.join("::"));
                }
                if sdk == ["Error"] && parts[0] != "Error" {
                    let tail: Vec<_> = path.segments.iter().skip(n).cloned().collect();
                    *path = syn::parse_quote!(soroban_sdk::Error);
                    path.segments.extend(tail);
                    return Ok(());
                }
                // Keep imported XDR functions and constants distinct from
                // similarly named local values and associated functions.
                if n == parts.len()
                    && path.segments.last().unwrap().arguments.is_none()
                    && (sdk == ["xdr", "VERSION"]
                        || sdk == ["xdr", "XDR_FILES_SHA256"]
                        || sdk.get(1).is_some_and(|s| s == "int128_helpers"))
                {
                    let last = Ident::new(sdk.last().unwrap(), path.segments[n - 1].ident.span());
                    *path = if sdk.len() == 3 {
                        syn::parse_quote!(xdr::int128_helpers::#last)
                    } else {
                        syn::parse_quote!(xdr::#last)
                    };
                    return Ok(());
                }
                sdk.pop().unwrap()
            }
        };
        if n == 1 && parts[0] == name && path.leading_colon.is_none() {
            return Ok(());
        }
        let mut tail = std::mem::take(&mut path.segments).into_iter().skip(n - 1);
        let mut first = tail.next().unwrap();
        first.ident = Ident::new(&name, first.ident.span());
        path.leading_colon = None;
        path.segments.push(first);
        path.segments.extend(tail);
        Ok(())
    }
}

fn qualify(path: &mut syn::Path, n: usize, qualified: &str) -> syn::Result<()> {
    let mut canonical: syn::Path = syn::parse_str(qualified)?;
    // The first token must still originate in the user's file. Otherwise
    // syn joins spans from two files and the diagnostic may read only
    // "rattle" instead of the complete clause that used a proof import.
    if qualified.starts_with("rattle::proof::") {
        canonical.segments[0]
            .ident
            .set_span(path.segments[0].ident.span());
    }
    // A qualified Bound::<T>::Included retains the type on the enum.
    // For an imported variant or Included::<T>, the type is on the tail.
    if n > 1 && qualified.starts_with("Bound::") && path.segments[n - 2].ident == "Bound" {
        canonical.segments[0].arguments = path.segments[n - 2].arguments.clone();
    }
    let mut tail = std::mem::take(&mut path.segments).into_iter().skip(n - 1);
    canonical.segments.last_mut().unwrap().arguments = tail.next().unwrap().arguments;
    canonical.segments.extend(tail);
    *path = canonical;
    Ok(())
}

impl VisitMut for Scope<'_> {
    fn visit_attribute_mut(&mut self, attr: &mut Attribute) {
        visit_mut::visit_attribute_mut(self, attr);
        if let Err(e) = self.declaration_options(attr) {
            self.error = Some(e);
        }
    }

    // Keep Rust's raw spelling on local bindings, but resolve every
    // SDK declaration and reference to its unescaped wire name. Do this
    // after parsing, so a keyword can never become source syntax.
    fn visit_signature_mut(&mut self, sig: &mut syn::Signature) {
        sig.ident = sig.ident.unraw();
        visit_mut::visit_signature_mut(self, sig);
    }

    fn visit_field_mut(&mut self, f: &mut syn::Field) {
        if let Some(id) = &mut f.ident {
            *id = id.unraw();
        }
        visit_mut::visit_field_mut(self, f);
    }

    fn visit_member_mut(&mut self, member: &mut syn::Member) {
        if let syn::Member::Named(id) = member {
            *id = id.unraw();
        }
    }

    fn visit_variant_mut(&mut self, v: &mut syn::Variant) {
        v.ident = v.ident.unraw();
        visit_mut::visit_variant_mut(self, v);
    }

    fn visit_expr_method_call_mut(&mut self, e: &mut syn::ExprMethodCall) {
        e.method = e.method.unraw();
        visit_mut::visit_expr_method_call_mut(self, e);
    }

    // A local shadows a value import only in its lexical scope. In a let
    // initializer, the old binding is still visible. Type paths are separate.
    fn visit_expr_path_mut(&mut self, e: &mut syn::ExprPath) {
        if !e
            .path
            .get_ident()
            .is_some_and(|id| self.bindings.iter().any(|s| id == s))
        {
            visit_mut::visit_expr_path_mut(self, e);
        }
    }

    fn visit_pat_mut(&mut self, pat: &mut syn::Pat) {
        if let syn::Pat::Ident(p) = pat {
            if p.subpat.is_none() && p.by_ref.is_none() && p.mutability.is_none() {
                match self.layout.resolve(&self.path, &[p.ident.to_string()], 0) {
                    Ok(Some((
                        Target::Variant(_)
                        | Target::Core(
                            "Ordering::Less"
                            | "Ordering::Equal"
                            | "Ordering::Greater"
                            | "IntErrorKind::Empty"
                            | "IntErrorKind::InvalidDigit"
                            | "IntErrorKind::PosOverflow"
                            | "IntErrorKind::NegOverflow"
                            | "IntErrorKind::Zero"
                            | "GetDisjointMutError::IndexOutOfBounds"
                            | "GetDisjointMutError::OverlappingIndices",
                        ),
                        1,
                    ))) => {
                        let ident = &p.ident;
                        *pat = syn::Pat::Path(syn::parse_quote!(#ident));
                    }
                    // An ambiguous constructor cannot become a new
                    // variable binding that matches every variant.
                    Err(e) => self.error = Some(e),
                    _ => {}
                }
            }
        }
        visit_mut::visit_pat_mut(self, pat);
    }

    fn visit_pat_ident_mut(&mut self, p: &mut syn::PatIdent) {
        self.bindings.push(p.ident.to_string());
        visit_mut::visit_pat_ident_mut(self, p);
    }

    fn visit_local_mut(&mut self, l: &mut syn::Local) {
        if let Some(init) = &mut l.init {
            self.visit_local_init_mut(init);
        }
        self.visit_pat_mut(&mut l.pat);
    }

    fn visit_arm_mut(&mut self, arm: &mut syn::Arm) {
        let before = self.bindings.len();
        visit_mut::visit_arm_mut(self, arm);
        self.bindings.truncate(before);
    }

    fn visit_block_mut(&mut self, block: &mut syn::Block) {
        let before = self.bindings.len();
        visit_mut::visit_block_mut(self, block);
        self.bindings.truncate(before);
    }

    fn visit_generic_argument_mut(&mut self, arg: &mut syn::GenericArgument) {
        if let syn::GenericArgument::Type(syn::Type::Path(p)) = arg {
            if let Some(n) = self.size(&p.path) {
                *arg = syn::GenericArgument::Const(syn::parse_quote!(#n));
                return;
            }
        }
        visit_mut::visit_generic_argument_mut(self, arg);
    }

    fn visit_expr_mut(&mut self, e: &mut syn::Expr) {
        // Address::executable may have no explicit type annotation. Keep
        // a user-defined type or method of the same name independent.
        if matches!(e, syn::Expr::MethodCall(m) if m.method == "executable")
            || matches!(e, syn::Expr::Call(c) if matches!(&*c.func, syn::Expr::Path(p)
                if (p.qself.is_some() || p.path.segments.len() > 1)
                    && p.path.segments.last().unwrap().ident == "executable"))
        {
            self.layout.executable_lookup.set(true);
        }
        if let syn::Expr::Path(p) = e {
            if let Some(n) = self.size(&p.path) {
                *e = syn::parse_quote!(#n);
                return;
            }
        }
        let before = self.bindings.len();
        match e {
            syn::Expr::ForLoop(f) => {
                self.visit_expr_mut(&mut f.expr);
                self.visit_pat_mut(&mut f.pat);
                self.visit_block_mut(&mut f.body);
            }
            syn::Expr::If(i) => {
                self.visit_expr_mut(&mut i.cond);
                self.visit_block_mut(&mut i.then_branch);
                self.bindings.truncate(before);
                if let Some((_, otherwise)) = &mut i.else_branch {
                    self.visit_expr_mut(otherwise);
                }
            }
            syn::Expr::Let(l) => {
                self.visit_expr_mut(&mut l.expr);
                self.visit_pat_mut(&mut l.pat);
                return;
            }
            _ => visit_mut::visit_expr_mut(self, e),
        }
        if matches!(
            e,
            syn::Expr::ForLoop(_) | syn::Expr::While(_) | syn::Expr::If(_) | syn::Expr::Closure(_)
        ) {
            self.bindings.truncate(before);
        }
    }

    fn visit_path_mut(&mut self, path: &mut syn::Path) {
        visit_mut::visit_path_mut(self, path);
        if let Err(e) = self.normalize(path) {
            self.error = Some(e);
        }
        if path.segments.len() > 1 {
            let last = &mut path.segments.last_mut().unwrap().ident;
            *last = last.unraw();
        }
    }

    fn visit_macro_mut(&mut self, m: &mut syn::Macro) {
        use quote::ToTokens;
        self.visit_path_mut(&mut m.path);
        if let Ok(mut args) =
            m.parse_body_with(Punctuated::<syn::Expr, Token![,]>::parse_terminated)
        {
            for arg in &mut args {
                self.visit_expr_mut(arg);
            }
            m.tokens = args.into_token_stream();
        }
    }

    fn visit_item_trait_mut(&mut self, item: &mut syn::ItemTrait) {
        self.rename(&mut item.ident);
        visit_mut::visit_item_trait_mut(self, item);
        for attr in &mut item.attrs {
            if let Err(e) = self.service_name(attr) {
                self.error = Some(e);
            }
        }
    }

    fn visit_item_const_mut(&mut self, item: &mut syn::ItemConst) {
        self.rename(&mut item.ident);
        visit_mut::visit_item_const_mut(self, item);
    }
}

pub(super) fn contents(
    input: ParseStream,
    layout: &Layout,
    path: Path,
    items: &mut Vec<Item>,
    traits: &mut traits::Traits,
) -> syn::Result<()> {
    let mut scope = layout.scope(path);
    while !input.is_empty() {
        let look = input.fork();
        let mut attrs = look.call(Attribute::parse_outer)?;
        scope.attributes(&mut attrs)?;
        look.parse::<Visibility>()?;
        if look.peek(Token![mod]) {
            if !attribute(&attrs)?.is_empty() {
                return Err(input.error("expected a module without attributes"));
            }
            input.call(Attribute::parse_outer)?;
            input.parse::<Visibility>()?;
            input.parse::<Token![mod]>()?;
            let mut path = scope.path.clone();
            path.push(input.parse::<Ident>()?.to_string());
            let block;
            braced!(block in input);
            let mut inner = block.call(Attribute::parse_inner)?;
            if crate_name::dependency(&path) {
                crate_name::take(&mut inner)?;
            }
            if inner.iter().any(|a| !is_doc_or_lint(a)) {
                return Err(block.error("unsupported module attribute"));
            }
            contents(&block, layout, path, items, traits)?;
        } else if look.peek(Token![fn]) {
            let mut body = contract::function(input, None, scope.nested())?;
            scope.body(&mut body)?;
            items.push(Item::Function(Box::new(body)));
        } else if look.peek(Token![impl]) {
            contract::implementation(input, items, traits, &mut scope)?;
        } else if look.peek(Token![trait])
            && attrs
                .iter()
                .all(|a| is_doc_or_lint(a) || a.path().is_ident("contracttrait"))
        {
            traits.declaration(input, &mut scope)?;
        } else if look.peek(Ident) && look.fork().parse::<Ident>()? == "invariant" {
            if scope.nested() || !attrs.is_empty() {
                return Err(
                    input.error("declare invariants at contract file scope without attributes")
                );
            }
            let mut clause = conditions::clause(input)?;
            for e in &mut clause.1 {
                scope.visit_expr_mut(e);
            }
            scope.check()?;
            items.push(Item::Invariant(clause));
        } else if look.peek(Ident) && look.parse::<Ident>()? == "conditions" {
            let mut group: conditions::Declaration = input.parse()?;
            group.resolve(&mut scope);
            items.push(Item::Conditions(group));
        } else if look.peek(Token![static]) {
            let tag = attribute(&input.call(Attribute::parse_outer)?)?;
            input.parse::<Token![static]>()?;
            let slot = input.parse::<Ident>()?.to_string();
            input.parse::<Token![:]>()?;
            let mut ty = input.parse()?;
            scope.visit_type_mut(&mut ty);
            input.parse::<Token![;]>()?;
            items.push(Item::Static(tag, slot, ty));
        } else {
            let mut item = input.parse::<syn::Item>()?;
            if matches!(&item, syn::Item::Use(u) if u.attrs.iter().all(is_doc_or_lint)) {
                continue;
            }
            if matches!(&item, syn::Item::ExternCrate(c)
             if c.ident=="alloc" && c.rename.is_none() && c.attrs.iter().all(is_doc_or_lint))
            {
                continue;
            }
            let mut results = BTreeSet::new();
            match &mut item {
                syn::Item::Struct(s) => s.ident = s.ident.unraw(),
                syn::Item::Enum(e) => e.ident = e.ident.unraw(),
                syn::Item::Trait(t) => {
                    for member in &t.items {
                        if let syn::TraitItem::Fn(f) = member {
                            if services::result(&f.sig) {
                                results.insert(f.sig.ident.unraw().to_string());
                            }
                        }
                    }
                }
                _ => {}
            }
            scope.visit_item_mut(&mut item);
            let item=match item {
                syn::Item::Struct(s)=>Item::Struct(s),
                syn::Item::Enum(e)=>Item::Enum(e),
                syn::Item::Const(c)=>Item::Constant(None,c),
                syn::Item::Type(t)=>Item::Alias(t),
                syn::Item::Macro(m) if m.mac.path.is_ident("contractmeta") && m.attrs.is_empty()=> Item::Metadata(m),
                syn::Item::Macro(m) if m.mac.path.is_ident("sol") && m.attrs.is_empty() => {
                    scope.check()?;
                    items.extend(m.mac.parse_body::<solidity::Records>()?.0);
                    continue;
                }
                syn::Item::Trait(t)=>Item::Trait(t,results),
                other=>return Err(syn::Error::new(other.span(),"expected a function, storage slot, constant, data type, event or contract client")),
            };
            items.push(item);
        }
        scope.check()?;
    }
    Ok(())
}
