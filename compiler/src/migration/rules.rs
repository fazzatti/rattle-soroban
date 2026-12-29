//! Starter specifications for narrow, recognizable SDK idioms. Unknown
//! statements or effects leave a TODO and require an explicit human rule.
pub(super) mod sdk;
use quote::ToTokens;
use syn::{punctuated::Punctuated, Block, Expr as E, Pat, Stmt, Token};

fn bare(mut e: &E) -> &E {
    if let E::Reference(r) = e {
        e = &r.expr;
    }
    e
}

fn atom(e: &E) -> Option<String> {
    match bare(e) {
        E::Path(p) if p.path.segments.len() == 1 => Some(p.to_token_stream().to_string()),
        E::Lit(l)
            if matches!(
                l.lit,
                syn::Lit::Bool(_) | syn::Lit::Int(_) | syn::Lit::Str(_)
            ) =>
        {
            Some(l.to_token_stream().to_string())
        }
        E::Call(c)
            if c.func.to_token_stream().to_string() == "String :: from_str"
                && c.args.len() == 2 =>
        {
            atom(&c.args[1])
        }
        _ => None,
    }
}

fn binding(local: &syn::Local) -> Option<(String, &E)> {
    let pat = match &local.pat {
        Pat::Type(t) => &*t.pat,
        p => p,
    };
    let Pat::Ident(id) = pat else { return None };
    Some((id.ident.to_string(), &local.init.as_ref()?.expr))
}

fn domain(e: &E) -> Option<String> {
    let E::MethodCall(area) = e else { return None };
    let E::MethodCall(storage) = &*area.receiver else {
        return None;
    };
    let id = area.method.to_string();
    (storage.method == "storage" && matches!(id.as_str(), "instance" | "persistent" | "temporary"))
        .then_some(id)
}

// A handle is usable only for its lexical name and exact domain. Two keys
// with the same spelling in different domains must never share a rule.
type Handle = Option<(String, String)>;
fn slot(e: &E, method: &str, n: usize, handle: &Handle) -> Option<String> {
    let E::MethodCall(access) = e else {
        return None;
    };
    if access.method != method || access.args.len() != n {
        return None;
    }
    let area = domain(&access.receiver).or_else(|| {
        let (name, area) = handle.as_ref()?;
        (atom(&access.receiver)? == *name).then(|| area.clone())
    })?;
    Some(format!("{area}[{}]", atom(&access.args[0])?))
}

fn read(e: &E, handle: &Handle) -> Option<(String, String)> {
    let E::MethodCall(m) = e else { return None };
    if m.method != "unwrap_or" || m.args.len() != 1 {
        return None;
    }
    let key = slot(&m.receiver, "get", 1, handle)?;
    let value = format!("old({key}).unwrap_or({})", atom(&m.args[0])?);
    Some((key, value))
}

fn single(e: &E, handle: &Handle) -> Option<Vec<String>> {
    if let Some((key, value)) = read(e, handle) {
        return Some(vec![
            format!("reads {{ {key} }}"),
            format!("ensures {{ result == {value} }}"),
        ]);
    }
    if let E::Macro(m) = e {
        if !m.mac.path.is_ident("vec") {
            return None;
        }
        let list = m
            .mac
            .parse_body_with(Punctuated::<E, Token![,]>::parse_terminated)
            .ok()?;
        let count = list.len().checked_sub(1)?;
        let mut clauses = vec![
            "reads {}".into(),
            format!("ensures {{ result.len() == {count} }}"),
        ];
        for (i, item) in list.iter().skip(1).enumerate() {
            clauses.push(format!(
                "ensures {{ result.get_unchecked({i}) == {} }}",
                atom(item)?
            ));
        }
        return Some(clauses);
    }
    Some(vec![
        "reads {}".into(),
        format!("ensures {{ result == {} }}", atom(e)?),
    ])
}

fn increment(stmts: &[Stmt], handle: &Handle) -> Option<Vec<String>> {
    let [Stmt::Local(first), step, Stmt::Expr(write, Some(_)), Stmt::Expr(ret, None)] = stmts
    else {
        return None;
    };
    let (before, load) = binding(first)?;
    let (key, old) = read(load, handle)?;
    let (after, add) = match step {
        Stmt::Expr(E::Binary(b), Some(_)) if matches!(b.op, syn::BinOp::AddAssign(_)) => {
            (before.clone(), b)
        }
        Stmt::Local(next) => {
            let (name, E::Binary(b)) = binding(next)? else {
                return None;
            };
            if !matches!(b.op, syn::BinOp::Add(_)) {
                return None;
            }
            (name, b)
        }
        _ => return None,
    };
    let E::MethodCall(set) = write else {
        return None;
    };
    if atom(&add.left)? != before
        || slot(write, "set", 2, handle)? != key
        || atom(&set.args[1])? != after
        || atom(ret)? != after
    {
        return None;
    }
    let step = atom(&add.right)?;
    if step == before {
        return None;
    }
    Some(vec![
        format!("reads {{ {key} }}"),
        format!("modifies {{ {key} }}"),
        format!("ensures {{ result == {old} + {step} }}"),
        format!("ensures {{ {key} == Some(result) }}"),
    ])
}

// Navigation aids only. A name cannot establish a policy, storage
// identity or success domain. Do not insert these into the contract.
pub(super) fn review(method: &str) -> Option<&'static str> {
    match method {
        "transfer" | "transfer_from" | "burn_from" => {
            Some("Check authority and aliasing before binding fungible and grant laws.")
        }
        "get_approved" => {
            Some("Check the delegate's identity as well as approval presence and expiry.")
        }
        "balance" => Some("Decide whether renewals are permitted or required with renews."),
        "deposit" | "withdraw" | "mint" | "redeem" => {
            Some("For a vault, name price replies and choose the corresponding rounding law.")
        }
        _ => None,
    }
}

pub(super) fn suggest(block: &Block) -> Option<Vec<String>> {
    let mut stmts = block.stmts.as_slice();
    // Empty SDK hooks have no effects. Keep their signature intact, since
    // the Soroban spec distinguishes an omitted return from `-> ()`.
    if stmts.is_empty() || matches!(stmts, [Stmt::Expr(E::Tuple(t), _)] if t.elems.is_empty()) {
        return Some(vec!["reads {}".into()]);
    }
    let mut handle = None;
    if let [Stmt::Local(first), rest @ ..] = stmts {
        let (name, value) = binding(first)?;
        if let Some(d) = domain(value) {
            handle = Some((name, d));
            stmts = rest;
        }
    }
    match stmts {
        [Stmt::Expr(e, None)] => single(e, &handle),
        _ => increment(stmts, &handle),
    }
}
