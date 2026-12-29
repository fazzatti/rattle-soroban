//! SDK declarations are a closed set of language constructs. There is
//! no runtime Env argument or dependency on Rust's procedural macros.
use super::*;
use syn::visit_mut::VisitMut;

pub(super) mod constants;
pub(super) mod conversions;

pub(super) fn implementation(
    input: ParseStream,
    items: &mut Vec<Item>,
    traits: &mut traits::Traits,
    scope: &mut modules::Scope,
) -> syn::Result<()> {
    let mut attrs = input.call(Attribute::parse_outer)?;
    scope.attributes(&mut attrs)?;
    let (mut helpers, attrs): (Vec<_>, Vec<_>) = attrs.into_iter().partition(|a| {
        a.path().is_ident("contractclient")
            || a.path().is_ident("contractargs")
            || a.path().is_ident("contractspecfn")
    });
    for attr in &mut helpers {
        scope.service_name(attr)?;
    }
    let defaults = attrs.iter().any(|a| {
        a.path().is_ident("contractimpl")
            && a.parse_args::<Ident>().is_ok_and(|i| i == "contracttrait")
    });
    let tag = if defaults && attrs.iter().filter(|a| !is_doc_or_lint(a)).count() == 1 {
        "contractimpl".to_owned()
    } else {
        attribute(&attrs)?
    };
    if !matches!(tag.as_str(), "" | "contractimpl") {
        return Err(input.error("expected #[contractimpl] on the contract implementation"));
    }
    input.parse::<Token![impl]>()?;
    let mut generics = input.parse::<syn::Generics>()?;
    let first = scope.ident(input)?;
    if input.peek(Token![<]) {
        if let Some(methods) = conversions::methods(&first) {
            if !tag.is_empty() || !helpers.is_empty() {
                return Err(input.error(
                    "use a concrete private SDK conversion impl without contract attributes",
                ));
            }
            items.push(conversions::parse(input, scope, &first, methods, generics)?);
            return Ok(());
        }
    }
    let local = input.peek(Token![for]);
    let target = if local {
        input.parse::<Token![for]>()?;
        scope.ident(input)?
    } else {
        if defaults {
            return Err(
                input.error("#[contractimpl(contracttrait)] requires impl Trait for Contract")
            );
        }
        first.clone()
    };
    let owner_args = receivers::header(input, &mut generics, tag.is_empty())?;
    if !helpers.is_empty() && owner_args.is_some() {
        return Err(input.error("SDK client helpers require a concrete impl"));
    }
    let mut service = services::Declaration::on_impl(&target, helpers);
    syn::visit_mut::VisitMut::visit_generics_mut(scope, &mut generics);
    scope.check()?;
    let block;
    braced!(block in input);
    let inherent = tag.is_empty() && !local;
    let mut header = tag.is_empty().then(|| {
        Box::new(traits::Local {
            trait_name: local.then(|| first.to_string()),
            extension: false,
            params: generics.clone(),
            types: BTreeMap::new(),
        })
    });
    if local && first != "CustomAccountInterface" {
        let owner = traits::Target {
            ident: target.clone(),
            generics,
            owner_args,
            service,
        };
        let types =
            traits.implementation(first, owner, !tag.is_empty(), defaults, &block, scope)?;
        if let Some(header) = &mut header {
            header.types = types;
        }
        items.push(Item::Impl(target.to_string(), header));
        return Ok(());
    }
    items.push(Item::Impl(target.to_string(), header));
    if local {
        if tag.is_empty() {
            return Err(input.error("use #[contractimpl] impl CustomAccountInterface for Account"));
        }
        let body = account_method(&block, &target, scope, traits)?;
        if let Some(mut declaration) = service {
            declaration.push(&body);
            items.push(Item::Service(declaration));
        }
        items.push(Item::Function(Box::new(body)));
        return Ok(());
    }
    while !block.is_empty() {
        if generics.params.is_empty() && constants::next(&block)? {
            items.push(constants::parse(&block, &target, scope)?);
            continue;
        }
        let mut body = function(&block, Some(&target), false)?;
        if !generics.params.is_empty() {
            receivers::attach(&mut body, &generics);
            body.owner_args = owner_args.clone();
        }
        scope.body(&mut body)?;
        body.inherent = inherent;
        if let Some(declaration) = &mut service {
            if body.public {
                declaration.push(&body);
                // Public Rust methods provide signatures to the helper
                // macros. The contractimpl marker alone controls exports.
                body.public = !inherent;
            }
        }
        items.push(Item::Function(Box::new(body)));
    }
    if let Some(declaration) = service {
        items.push(Item::Service(declaration));
    }
    Ok(())
}

pub(super) fn function(
    input: ParseStream,
    owner: Option<&Ident>,
    nested: bool,
) -> syn::Result<Body> {
    let attrs = input.call(Attribute::parse_outer)?;
    let tag = attribute(&attrs)?;
    let public = matches!(input.parse::<Visibility>()?, Visibility::Public(_))
        && (!nested || tag == "contract");
    if owner.is_some() {
        if !tag.is_empty() && !matches!((&*tag, public), ("view" | "total", false)) {
            return Err(input.error(
                "put #[contract] on the contract struct and #[contractimpl] on its impl block",
            ));
        }
    } else if (public && tag != "contract") || (!public && !matches!(&*tag, "" | "total" | "view"))
    {
        return Err(input.error("use #[contract] pub fn for exports or fn for a private helper"));
    }
    let sig = input.parse()?;
    let mut rules = vec![];
    while !input.peek(syn::token::Brace) {
        rules.push(conditions::clause(input)?);
    }
    Ok(Body {
        associated: owner.map(ToString::to_string),
        public,
        view: tag == "view",
        rules,
        ..local_method(&attrs, sig, input.parse()?)
    })
}

pub(super) fn local_method(attrs: &[Attribute], sig: syn::Signature, block: syn::Block) -> Body {
    Body {
        doc: docs(attrs),
        client_result: services::result(&sig),
        sig,
        callbacks: Default::default(),
        handles: Default::default(),
        associated: None,
        inherent: false,
        trait_name: None,
        owner_args: None,
        custom_auth: false,
        public: false,
        view: false,
        rules: vec![],
        block,
    }
}

pub(super) fn environment(ty: &syn::Type) -> bool {
    let ty = match ty {
        syn::Type::Reference(r) if r.mutability.is_none() => &*r.elem,
        t => t,
    };
    matches!(ty,syn::Type::Path(p) if p.qself.is_none() && p.path.is_ident("Env"))
}

// The first argument is supplied by Soroban and never appears in the
// callable signature. This also applies to SDK client trait declarations.
pub(super) fn take_env(sig: &mut syn::Signature) -> Res<Option<String>> {
    let mut found = None;
    for (i, arg) in sig.inputs.iter().enumerate() {
        if let syn::FnArg::Typed(arg) = arg {
            if !environment(&arg.ty) {
                continue;
            }
            if i != 0 {
                return Err(format!("{}: Env must be the first parameter", sig.ident));
            }
            if matches!(arg.pat.as_ref(), syn::Pat::Wild(_)) {
                // Keep the implicit parameter for associated calls without
                // making any ordinary identifier refer to this environment.
                found = Some("_".to_string());
                continue;
            }
            let syn::Pat::Ident(p) = arg.pat.as_ref() else {
                return Err("give the environment parameter a name".into());
            };
            if p.ident == "result"
                || p.mutability.is_some()
                || p.by_ref.is_some()
                || p.subpat.is_some()
            {
                return Err("expected an immutable Env binding".into());
            }
            found = Some(p.ident.to_string());
        }
    }
    if found.is_some() {
        sig.inputs = std::mem::take(&mut sig.inputs)
            .into_iter()
            .skip(1)
            .collect()
    }
    Ok(found)
}

// contractclient and contractargs may decorate the same declaration.
// They create separate types with identical parameter lists.
pub(super) fn bindings(
    attrs: &[Attribute],
    default: &str,
    names: &mut BTreeSet<String>,
    services: &mut services::Index,
) -> Res<Vec<(String, String)>> {
    let mut outputs = vec![];
    let mut seen = BTreeSet::new();
    for attr in attrs.iter().filter(|a| !is_doc_or_lint(a)) {
        let tag = attribute(std::slice::from_ref(attr)).map_err(syn_diagnostic)?;
        if !seen.insert(tag.clone())
            || (seen.len() > 1
                && seen.iter().any(|t| {
                    !matches!(
                        t.as_str(),
                        "contractclient" | "contractargs" | "contractspecfn"
                    )
                }))
        {
            return Err("unexpected additional attribute".into());
        }
        if tag == "contractspecfn" {
            let options = specs::spec(attr).map_err(syn_diagnostic)?;
            if options.export {
                return Err("use spec_export = false on a contracttrait or export = false on contractspecfn in an executable contract. Only #[contractimpl] can publish callable entries".into());
            }
            services.record(&tag, &options.name, false);
            outputs.push((tag, options.name));
            continue;
        }
        let options = services::options(attr).map_err(syn_diagnostic)?;
        let named = options.name.is_some();
        let id = options
            .name
            .map(|s| s.value())
            .unwrap_or_else(|| default.to_owned());
        if id.is_empty() {
            return Err(format!("give #[{tag}] a name on an impl"));
        }
        if (!options.extension && named && !names.insert(id.clone()))
            || outputs.iter().any(|(_, n)| n == &id)
        {
            return Err(format!("duplicate client name {id}"));
        }
        services.record(&tag, &id, options.extension);
        outputs.push((tag, id));
    }
    Ok(outputs)
}

pub(super) fn services(
    defs: &mut Defs,
    names: &mut BTreeSet<String>,
    declaration: services::Declaration,
    sdk: bool,
    services: &mut services::Index,
) -> Res<()> {
    let bindings = bindings(
        &declaration.attrs,
        &declaration.default_name,
        names,
        services,
    )?;
    let standalone = sdk && declaration.owner.is_none() && bindings.len() == 1;
    for (tag, alias) in bindings {
        let declarations = match tag.as_str() {
            "contractclient" => {
                defs.client_types.insert(alias.clone());
                &mut defs.clients
            }
            "contractargs" => &mut defs.builders,
            "contractspecfn" => &mut defs.spec_functions,
            "contractinterface" => &mut defs.interfaces,
            _ => return Err("expected #[contractclient] or #[contractinterface]".into()),
        };
        for f in &declaration.methods {
            let mut sig = f.sig.clone();
            take_env(&mut sig)?;
            let method = format!("{alias}::{}", sig.ident);
            let id = sig.ident.to_string();
            if id.starts_with("__") {
                if !matches!(id.as_str(), "__constructor" | "__check_auth")
                    || (tag == "contractclient" && declaration.default_name == alias)
                {
                    return Err(format!("reserved contract entry {id}"));
                }
                // SDK clients omit host callbacks. Their argument tuples
                // and raw specs still exist for deployment and tooling.
                if tag == "contractclient" {
                    continue;
                }
            }
            let client_wrapper =
                standalone && tag == "contractclient" && alias != declaration.default_name;
            let mut signature =
                signature_with_client(&sig, true, &defs.names, sdk, client_wrapper)?;
            signature.client_result = f.client_result;
            if tag == "contractspecfn" {
                defs.docs.insert(method.clone(), f.doc.clone());
            }
            services::insert(declarations, method, signature)?;
        }
    }
    Ok(())
}

pub(super) fn generated(defs: &mut Defs, names: &BTreeSet<String>) -> Res<()> {
    // Each #[contract] creates its own client. A single Wasm module
    // still has one export namespace, checked when collecting signatures.
    for contract in &defs.contracts {
        let args = format!("{contract}Args");
        let client = format!("{contract}Client");
        for alias in [&args, &client] {
            if names.contains(alias) {
                return Err(format!("duplicate generated contract type {alias}"));
            }
        }
        for (method, sig) in &defs.functions {
            if sig.public && defs.associated.get(method) == Some(contract) {
                services::insert(&mut defs.builders, format!("{args}::{method}"), sig.clone())?;
                if !method.starts_with("__") {
                    services::insert(
                        &mut defs.clients,
                        format!("{client}::{method}"),
                        sig.clone(),
                    )?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn sdk_size(path: &[String]) -> Option<u32> {
    // Generated XDR constants are re-exported in both namespaces.
    let xdr = match path {
        [module, id] if module == "xdr" => Some(id),
        [module, group, id] if module == "xdr" && group == "r#const" => Some(id),
        _ => None,
    };
    if let Some(id) = xdr {
        return Some(match id.as_str() {
            "AUTH_MSG_FLAG_FLOW_CONTROL_BYTES_REQUESTED" => {
                stellar_xdr::AUTH_MSG_FLAG_FLOW_CONTROL_BYTES_REQUESTED
            }
            "CONTRACT_COST_COUNT_LIMIT" => stellar_xdr::CONTRACT_COST_COUNT_LIMIT,
            "LIQUIDITY_POOL_FEE_V18" => stellar_xdr::LIQUIDITY_POOL_FEE_V18,
            "MASK_ACCOUNT_FLAGS" => stellar_xdr::MASK_ACCOUNT_FLAGS,
            "MASK_ACCOUNT_FLAGS_V17" => stellar_xdr::MASK_ACCOUNT_FLAGS_V17,
            "MASK_CLAIMABLE_BALANCE_FLAGS" => stellar_xdr::MASK_CLAIMABLE_BALANCE_FLAGS,
            "MASK_LEDGER_HEADER_FLAGS" => stellar_xdr::MASK_LEDGER_HEADER_FLAGS,
            "MASK_OFFERENTRY_FLAGS" => stellar_xdr::MASK_OFFERENTRY_FLAGS,
            "MASK_TRUSTLINE_FLAGS" => stellar_xdr::MASK_TRUSTLINE_FLAGS,
            "MASK_TRUSTLINE_FLAGS_V13" => stellar_xdr::MASK_TRUSTLINE_FLAGS_V13,
            "MASK_TRUSTLINE_FLAGS_V17" => stellar_xdr::MASK_TRUSTLINE_FLAGS_V17,
            "MAX_OPS_PER_TX" => stellar_xdr::MAX_OPS_PER_TX,
            "MAX_SIGNERS" => stellar_xdr::MAX_SIGNERS,
            "SCSYMBOL_LIMIT" => stellar_xdr::SCSYMBOL_LIMIT,
            "SC_SPEC_DOC_LIMIT" => stellar_xdr::SC_SPEC_DOC_LIMIT,
            "SC_SPEC_TYPE_NAME_LIMIT" => stellar_xdr::SC_SPEC_TYPE_NAME_LIMIT,
            "TX_ADVERT_VECTOR_MAX_SIZE" => stellar_xdr::TX_ADVERT_VECTOR_MAX_SIZE,
            "TX_DEMAND_VECTOR_MAX_SIZE" => stellar_xdr::TX_DEMAND_VECTOR_MAX_SIZE,
            _ => return None,
        });
    }
    let [crypto, service, name] = path else {
        return None;
    };
    if crypto != "crypto" {
        return None;
    }
    match (service.as_str(), name.as_str()) {
        ("bls12_381", "FP_SERIALIZED_SIZE") => Some(48),
        ("bls12_381", "FP2_SERIALIZED_SIZE" | "G1_SERIALIZED_SIZE") => Some(96),
        ("bls12_381", "G2_SERIALIZED_SIZE") => Some(192),
        ("bn254", "BN254_FP_SERIALIZED_SIZE") => Some(32),
        ("bn254", "BN254_G1_SERIALIZED_SIZE") => Some(64),
        ("bn254", "BN254_G2_SERIALIZED_SIZE") => Some(128),
        _ => None,
    }
}

// SDK service handles are local, never types in a contract's XDR. Keep
// their qualified path for the frontend, even across renamed imports.
pub(in crate::soroban) fn sdk_service(path: &[String]) -> bool {
    match path {
        [module, id] => matches!(
            (module.as_str(), id.as_str()),
            (
                "storage",
                "Storage" | "Instance" | "Temporary" | "Persistent"
            ) | ("executable_refs", "ExecutableRefs")
                | ("events", "Events")
                | ("prng", "Prng")
                | ("ledger", "Ledger")
                | ("logs", "Logs")
                | ("crypto", "Crypto" | "CryptoHazmat")
                | (
                    "deploy",
                    "Deployer" | "DeployerWithAddress" | "DeployerWithAsset"
                )
                | ("custom_account", "CustomAccount")
        ),
        [root, module, id] if root == "crypto" => matches!(
            (module.as_str(), id.as_str()),
            ("bls12_381", "Bls12_381") | ("bn254", "Bn254")
        ),
        _ => false,
    }
}

// Pinned SDK 30.1.0 source aliases. Resolve only after a real SDK
// namespace has been selected. In particular the two Fr names are
// different types with the same wire shape.
pub(super) fn sdk_alias(path: &[String]) -> Option<&'static str> {
    match path {
        [module, item] => match (module.as_str(), item.as_str()) {
            ("data", "Data") => Some("soroban_sdk::storage::Storage"),
            ("token", "Interface") => Some("TokenInterface"),
            ("crypto", "BnScalar") => Some("Bn254Fr"),
            _ => None,
        },
        [module, service, item] if module == "crypto" => match (service.as_str(), item.as_str()) {
            ("bls12_381", "G1Affine") => Some("Bls12381G1Affine"),
            ("bls12_381", "G2Affine") => Some("Bls12381G2Affine"),
            ("bls12_381", "Fp") => Some("Bls12381Fp"),
            ("bls12_381", "Fp2") => Some("Bls12381Fp2"),
            ("bls12_381", "Fr") => Some("Bls12381Fr"),
            ("bn254", "Fr") => Some("Bn254Fr"),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn sdk_import(path: &[String]) -> bool {
    if sdk_service(path) || sdk_alias(path).is_some() {
        return true;
    }
    match path {
        [id] => {
            matches!(
                id.as_str(),
                "Env"
                    | "Val"
                    | "Error"
                    | "Address"
                    | "MuxedAddress"
                    | "Bytes"
                    | "Symbol"
                    | "String"
                    | "Timepoint"
                    | "Duration"
                    | "U256"
                    | "I256"
                    | "InvokeError"
                    | "Executable"
                    | "ContractExecutable"
                    | "ContractExecutableRef"
                    | "contract"
                    | "contractimpl"
                    | "contracttrait"
                    | "contractspecfn"
                    | "contractmeta"
                    | "contractclient"
                    | "contracttype"
                    | "contracterror"
                    | "contractevent"
                    | "symbol_short"
                    | "log"
                    | "assert_in_contract"
                    | "assert_with_error"
                    | "panic_with_error"
                    | "panic_error"
                    | "bytes"
                    | "bytesn"
                    | "vec"
                    | "map"
                    | "BytesN"
                    | "Vec"
                    | "Map"
                    | "IntoVal"
                    | "TryFromVal"
                    | "FromVal"
                    | "TryIntoVal"
                    | "ConversionError"
                    | "Event"
                    | "SpecShakingMarker"
                    | "TryFromValForContractFn"
                    | "TryFromValForCheckAuthPayload"
                    | "Topics"
                    | "ConstructorArgs"
                    | "contractargs"
                    | "contractfile"
                    | "contractimport"
            )
        }
        [module, id] => match module.as_str() {
            "unwrap" => matches!(id.as_str(), "UnwrapOptimized" | "UnwrapInfallible"),
            "xdr" => {
                sdk_size(path).is_some()
                    || matches!(
                        id.as_str(),
                        "ScVal"
                            | "ScValType"
                            | "ToXdr"
                            | "FromXdr"
                            | "ReadXdr"
                            | "WriteXdr"
                            | "Enum"
                            | "Union"
                            | "Name"
                            | "Variants"
                            | "Validate"
                            | "Discriminant"
                            | "VERSION"
                            | "XDR_FILES_SHA256"
                            | "TimePoint"
                            | "UInt128Parts"
                            | "Int128Parts"
                            | "UInt256Parts"
                            | "Int256Parts"
                            | "ScNonceKey"
                            | "Duration"
                            | "ScErrorType"
                            | "ScErrorCode"
                            | "ScError"
                    )
            }
            "iter" => matches!(id.as_str(), "UnwrappedEnumerable" | "UnwrappedIter"),
            "events" => matches!(id.as_str(), "Event" | "Topics"),
            "prng" => matches!(
                id.as_str(),
                "Fill" | "Gen" | "GenLen" | "GenRange" | "Shuffle" | "ToShuffled"
            ),
            "token" => matches!(
                id.as_str(),
                "Client"
                    | "TokenClient"
                    | "TokenInterface"
                    | "StellarAssetInterface"
                    | "StellarAssetClient"
                    | "TokenArgs"
                    | "StellarAssetArgs"
                    | "TokenFnSpec"
                    | "StellarAssetFnSpec"
            ),
            "auth" => matches!(
                id.as_str(),
                "Context"
                    | "CustomAccountInterface"
                    | "InvokerContractAuthEntry"
                    | "SubContractInvocation"
                    | "ContractContext"
                    | "ContractExecutable"
                    | "ContractExecutableRef"
                    | "CreateContractHostFnContext"
                    | "CreateContractWithConstructorHostFnContext"
            ),
            "address_payload" => id == "AddressPayload",
            "crypto" => id == "Hash",
            _ => false,
        },
        [module, sub, id] if module == "xdr" => match sub.as_str() {
            "int128_helpers" => matches!(
                id.as_str(),
                "i128_hi"
                    | "i128_lo"
                    | "i128_from_pieces"
                    | "u128_hi"
                    | "u128_lo"
                    | "u128_from_pieces"
            ),
            _ => sdk_size(path).is_some(),
        },
        [crypto, service, id] if crypto == "crypto" => {
            sdk_size(path).is_some()
                || Wrapper::parse(id).is_some_and(|kind| kind.service() == service)
        }
        _ => false,
    }
}

// The SDK gives only this reserved argument a trusted Hash<32>. Its wire
// type is BytesN<32>. No user-facing function can import a trusted digest.
fn account_method(
    block: ParseStream,
    target: &Ident,
    scope: &mut modules::Scope,
    traits: &mut traits::Traits,
) -> syn::Result<Body> {
    let mut signature = None;
    let mut error = None;
    let mut method = None;
    while !block.is_empty() {
        let look = block.fork();
        look.call(Attribute::parse_outer)?;
        look.parse::<Visibility>()?;
        if !look.peek(Token![type]) {
            let mut body = function(block, Some(target), false)?;
            if method.is_some() || body.public || body.view {
                return Err(
                    block.error("expected a single fn __check_auth in CustomAccountInterface")
                );
            }
            body.public = true;
            scope.body(&mut body)?;
            method = Some(body);
            continue;
        }
        let mut item = block.parse::<syn::ItemType>()?;
        if !matches!(item.vis, Visibility::Inherited)
            || !item.generics.params.is_empty()
            || item.generics.where_clause.is_some()
            || !attribute(&item.attrs)?.is_empty()
        {
            return Err(block.error("expected concrete Signature and Error types"));
        }
        scope.associated_type(&Default::default(), &mut item.ty)?;
        match item.ident.to_string().as_str() {
            "Signature" if signature.is_none() => signature = Some(item.ty),
            "Error" if error.is_none() => error = Some(item.ty),
            _ => return Err(block.error("declare Signature and Error once each")),
        }
    }
    let (Some(signature), Some(error)) = (signature, error) else {
        return Err(block.error("CustomAccountInterface requires Signature and Error"));
    };
    let Some(mut body) = method.filter(|b| b.sig.ident == "__check_auth") else {
        return Err(block.error("expected a single fn __check_auth in CustomAccountInterface"));
    };
    let mut projections = Projections::default();
    projections.insert(
        "Self",
        "CustomAccountInterface",
        BTreeMap::from([
            ("Signature".into(), (*signature).clone()),
            ("Error".into(), (*error).clone()),
        ]),
    );
    projections.body(&mut body);
    let actual = body.sig.clone();
    let mut args = body.sig.inputs.iter_mut();
    let (
        Some(syn::FnArg::Typed(env)),
        Some(syn::FnArg::Typed(payload)),
        Some(syn::FnArg::Typed(_)),
        Some(syn::FnArg::Typed(_)),
        None,
    ) = (
        args.next(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
    )
    else {
        return Err(block.error("__check_auth expects Env, Hash<32>, Signature and Vec<Context>"));
    };
    // The SDK macro recognizes its injected Env by the final segment.
    if !matches!(env.ty.as_ref(), syn::Type::Path(ty) if ty.path.is_ident("Env")) {
        return Err(block.error("invalid CustomAccountInterface argument types"));
    }
    traits.accounts.push(traits::Account {
        actual,
        signature: *signature,
        error: *error,
    });
    payload.ty = syn::parse_quote!(BytesN<32>);
    body.custom_auth = true;
    Ok(body)
}
