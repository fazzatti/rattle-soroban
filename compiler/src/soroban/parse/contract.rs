//! SDK declarations are a closed set of language constructs. There is
//! no runtime Env argument or dependency on Rust's procedural macros.
use super::*;

pub(super) fn implementation(input: ParseStream, items: &mut Vec<Item>) -> syn::Result<()> {
    let tag = attribute(&input.call(Attribute::parse_outer)?)?;
    if !matches!(tag.as_str(), "" | "contractimpl") {
        return Err(input.error("expected #[contractimpl] on the contract implementation"));
    }
    input.parse::<Token![impl]>()?;
    let first = input.parse::<Ident>()?;
    let account = input.peek(Token![for]);
    let target = if account {
        if first != "CustomAccountInterface" || tag != "contractimpl" {
            return Err(input.error("use #[contractimpl] impl CustomAccountInterface for Account"));
        }
        input.parse::<Token![for]>()?;
        input.parse::<Ident>()?
    } else {
        first
    };
    let block;
    braced!(block in input);
    items.push(Item::Impl(target.to_string()));
    if account {
        items.push(Item::Function(account_method(&block)?));
        return Ok(());
    }
    while !block.is_empty() {
        let body = function(&block, true)?;
        if body.public && tag.is_empty() {
            return Err(syn::Error::new(
                body.sig.ident.span(),
                "public contract methods need #[contractimpl] on the impl block",
            ));
        }
        items.push(Item::Function(body));
    }
    Ok(())
}

pub(super) fn function(input: ParseStream, associated: bool) -> syn::Result<Body> {
    let attrs = input.call(Attribute::parse_outer)?;
    let tag = attribute(&attrs)?;
    let public = matches!(input.parse::<Visibility>()?, Visibility::Public(_));
    if associated {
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
        let keyword = input.parse::<Ident>()?;
        let entries;
        braced!(entries in input);
        let args = Punctuated::<syn::Expr, Token![,]>::parse_terminated(&entries)?;
        rules.push((keyword, args.into_iter().collect()));
    }
    Ok(Body {
        doc: docs(&attrs),
        sig,
        associated,
        custom_auth: false,
        public,
        view: tag == "view",
        rules,
        block: input.parse()?,
    })
}

fn environment(ty: &syn::Type) -> bool {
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

pub(super) fn client_name(attrs: &[Attribute], default: &str) -> Res<String> {
    let mut client = None;
    for attr in attrs {
        if attr.path().is_ident("contractclient") && matches!(attr.meta, syn::Meta::List(_)) {
            attr.parse_nested_meta(|item| {
                if !item.path.is_ident("name") || client.is_some() {
                    return Err(item.error("expected #[contractclient(name = \"MyClient\")]"));
                }
                let literal: syn::LitStr = item.value()?.parse()?;
                let id = literal.value();
                if syn::parse_str::<Ident>(&id).is_err() {
                    return Err(item.error("invalid client name"));
                }
                client = Some(id);
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(client.unwrap_or_else(|| default.to_owned()))
}

pub(super) fn sdk_import(item: &syn::ItemUse) -> bool {
    use syn::UseTree;
    fn known(t: &UseTree) -> bool {
        match t {
            UseTree::Group(g) => g.items.iter().all(known),
            UseTree::Glob(_) => true,
            UseTree::Path(p) if p.ident == "unwrap" => {
                matches!(&*p.tree, UseTree::Name(n) if n.ident == "UnwrapOptimized")
            }
            UseTree::Path(p) if p.ident == "token" => {
                fn token(t: &UseTree) -> bool {
                    match t {
                        UseTree::Group(g) => g.items.iter().all(token),
                        UseTree::Name(n) => {
                            matches!(
                                &*n.ident.to_string(),
                                "TokenClient"
                                    | "StellarAssetClient"
                                    | "TokenArgs"
                                    | "StellarAssetArgs"
                            )
                        }
                        _ => false,
                    }
                }
                token(&p.tree)
            }
            UseTree::Path(p) if p.ident == "auth" => {
                fn auth(t: &UseTree) -> bool {
                    match t {
                        UseTree::Group(g) => g.items.iter().all(auth),
                        UseTree::Name(n) => matches!(
                            n.ident.to_string().as_str(),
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
                        _ => false,
                    }
                }
                auth(&p.tree)
            }
            UseTree::Path(p) if p.ident == "crypto" => {
                fn crypto(t: &UseTree) -> bool {
                    match t {
                        UseTree::Group(g) => g.items.iter().all(crypto),
                        UseTree::Name(n) => n.ident == "Hash",
                        UseTree::Path(p) => {
                            fn wrapper(t: &UseTree, service: &str) -> bool {
                                match t {
                                    UseTree::Name(n) => Wrapper::parse(&n.ident.to_string())
                                        .is_some_and(|k| k.service() == service),
                                    UseTree::Group(g) => {
                                        g.items.iter().all(|i| wrapper(i, service))
                                    }
                                    _ => false,
                                }
                            }
                            wrapper(&p.tree, &p.ident.to_string())
                        }
                        _ => false,
                    }
                }
                crypto(&p.tree)
            }
            UseTree::Name(n) => {
                let id = n.ident.to_string();
                Ty::simple(&id).is_some()
                    || matches!(
                        &*id,
                        "Env"
                            | "InvokeError"
                            | "ContractExecutable"
                            | "ContractExecutableRef"
                            | "contract"
                            | "contractimpl"
                            | "contractmeta"
                            | "contractclient"
                            | "contracttype"
                            | "contracterror"
                            | "contractevent"
                            | "symbol_short"
                            | "log"
                            | "assert_with_error"
                            | "panic_with_error"
                            | "token"
                            | "bytes"
                            | "bytesn"
                            | "vec"
                            | "map"
                            | "BytesN"
                            | "Vec"
                            | "Map"
                            | "IntoVal"
                            | "TryFromVal"
                    )
            }
            _ => false,
        }
    }
    matches!(&item.tree,UseTree::Path(p) if p.ident=="soroban_sdk" && known(&p.tree))
        && item.attrs.iter().all(|a| a.path().is_ident("doc"))
}

pub(super) fn auth_import(tree: &syn::UseTree) -> bool {
    match tree {
        syn::UseTree::Path(p) => p.ident == "auth" || auth_import(&p.tree),
        syn::UseTree::Group(g) => g.items.iter().any(auth_import),
        _ => false,
    }
}

// The SDK gives only this reserved argument a trusted Hash<32>. Its wire
// type is BytesN<32>. No user-facing function can import a trusted digest.
fn account_method(block: ParseStream) -> syn::Result<Body> {
    use quote::ToTokens;
    let mut signature = None;
    let mut error = None;
    while block.peek(Token![type]) {
        let item = block.parse::<syn::ItemType>()?;
        if !item.generics.params.is_empty() || !item.attrs.is_empty() {
            return Err(block.error("expected concrete Signature and Error types"));
        }
        match item.ident.to_string().as_str() {
            "Signature" if signature.is_none() => signature = Some(item.ty),
            "Error" if error.is_none() => error = Some(item.ty),
            _ => return Err(block.error("declare Signature and Error once each")),
        }
    }
    let (Some(signature), Some(error)) = (signature, error) else {
        return Err(block.error("CustomAccountInterface requires Signature and Error"));
    };
    let mut body = function(block, true)?;
    if !block.is_empty() || body.public || body.view || body.sig.ident != "__check_auth" {
        return Err(block.error("expected a single fn __check_auth in CustomAccountInterface"));
    }
    let mut args = body.sig.inputs.iter_mut();
    let (
        Some(syn::FnArg::Typed(env)),
        Some(syn::FnArg::Typed(payload)),
        Some(syn::FnArg::Typed(sig)),
        Some(syn::FnArg::Typed(contexts)),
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
    let text = |t: &syn::Type| t.to_token_stream().to_string().replace(' ', "");
    if text(&env.ty) != "Env"
        || text(&payload.ty) != "Hash<32>"
        || text(&contexts.ty) != "Vec<Context>"
        || !(text(&sig.ty) == "Self::Signature" || text(&sig.ty) == text(&signature))
    {
        return Err(block.error("invalid CustomAccountInterface argument types"));
    }
    let syn::ReturnType::Type(_, output) = &mut body.sig.output else {
        return Err(block.error("__check_auth must return Result<(), Self::Error>"));
    };
    if text(output) != "Result<(),Self::Error>"
        && text(output) != format!("Result<(),{}>", text(&error))
    {
        return Err(block.error("__check_auth result must use the declared Error type"));
    }
    payload.ty = syn::parse_quote!(BytesN<32>);
    sig.ty = signature;
    *output = syn::parse_quote!(Result<(), #error>);
    body.public = true;
    body.custom_auth = true;
    Ok(body)
}
