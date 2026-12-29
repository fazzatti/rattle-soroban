//! Extra starter rules for complete SDK method shapes. Never synthesize a
//! frame from a subset of the statements. The executable comparison in
//! source::select and the ordinary proof checks still apply to these rules.
use super::{bare, binding, domain};
#[path = "values.rs"]
mod values;
use syn::ext::IdentExt;
use syn::{
    BinOp, Expr as E, ExprMethodCall as Method, FnArg, Ident, Item, Lit, Pat, Signature, Stmt, Type,
};

fn id(expr: &E) -> Option<&Ident> {
    let E::Path(p) = bare(expr) else { return None };
    p.path.get_ident()
}

fn named(ty: &Type, name: &str) -> bool {
    matches!(ty, Type::Path(p) if p.path.is_ident(name))
}

fn parameter_type<'a>(sig: &'a Signature, name: &Ident) -> Option<&'a Type> {
    sig.inputs.iter().find_map(|p| match p {
        FnArg::Typed(p) if matches!(&*p.pat, Pat::Ident(i) if i.ident == *name) => Some(&*p.ty),
        _ => None,
    })
}

fn parameter(sig: &Signature, name: &Ident, ty: &str) -> bool {
    parameter_type(sig, name).is_some_and(|t| named(t, ty))
}

fn output(sig: &Signature) -> Option<&Type> {
    match &sig.output {
        syn::ReturnType::Type(_, ty) => Some(ty),
        _ => None,
    }
}

// Only names, integer and boolean literals can be replayed outside the
// body. In particular, never evaluate an effectful default or TTL twice.
fn value(expr: &E) -> Option<String> {
    match bare(expr) {
        E::Lit(l) if matches!(l.lit, Lit::Int(_) | Lit::Bool(_)) => super::atom(expr),
        e => Some(id(e)?.to_string()),
    }
}

fn tag(expr: &E) -> Option<(&Ident, &Ident)> {
    let E::Path(p) = bare(expr) else { return None };
    let path = &p.path.segments;
    (path.len() == 2).then(|| (&path[0].ident, &path[1].ident))
}

fn variant(expr: &E) -> Option<String> {
    let (ty, name) = tag(expr)?;
    Some(format!("{ty}::{name}"))
}

// Two expressions can address the same entry even if their spelling
// differs. Within a domain accept only distinct unit tags from a single
// unambiguous SDK enum declaration, never arbitrary names or constants.
fn distinct(items: &[&Item], a: &E, b: &E) -> bool {
    let (Some((left, a)), Some((right, b))) = (tag(a), tag(b)) else {
        return false;
    };
    if left != right || a.unraw() == b.unraw() {
        return false;
    }
    let mut enums = items.iter().filter_map(|item| match item {
        Item::Enum(e) if e.ident == *left => Some(e),
        _ => None,
    });
    let Some(decl) = enums.next() else {
        return false;
    };
    enums.next().is_none()
        && decl
            .attrs
            .iter()
            .any(|attr| attr.path().is_ident("contracttype"))
        && [a, b].iter().all(|name| {
            decl.variants
                .iter()
                .any(|v| v.ident == **name && matches!(v.fields, syn::Fields::Unit))
        })
}

fn key(sig: &Signature, expr: &E) -> Option<String> {
    let E::Call(c) = bare(expr) else {
        return variant(expr).or_else(|| value(expr));
    };
    if c.args.len() != 1 {
        return None;
    }
    let owner = match &c.args[0] {
        E::MethodCall(m) if m.method == "clone" && m.args.is_empty() => id(&m.receiver)?,
        arg => id(arg)?,
    };
    let tag = variant(&c.func)?;
    parameter(sig, owner, "Address").then(|| format!("{tag}({owner})"))
}

// Keep both the domain and the original environment in effect declarations.
fn storage<'a>(sig: &Signature, call: &'a Method) -> Option<(&'a Ident, String)> {
    let E::MethodCall(area) = &*call.receiver else {
        return None;
    };
    let E::MethodCall(root) = &*area.receiver else {
        return None;
    };
    let env = id(&root.receiver)?;
    let d = domain(&call.receiver)?;
    (area.args.is_empty() && root.args.is_empty() && parameter(sig, env, "Env")).then_some((env, d))
}

fn ttl(sig: &Signature, call: &Method, allow_keyed: bool) -> Option<String> {
    let (env, area) = storage(sig, call)?;
    let method = &call.method;
    let n = match method.to_string().as_str() {
        "extend_ttl" => 2,
        "extend_ttl_with_limits" if area != "temporary" => 3,
        _ => return None,
    };
    let mut args = Vec::new();
    let mut it = call.args.iter();
    let frame = if area == "instance" {
        "uses"
    } else {
        // A counter's ordinary write permission could mask a different
        // keyed extension. Only suggest keyed TTL as an isolated effect.
        if !allow_keyed {
            return None;
        }
        args.push(format!("&{}", key(sig, it.next()?)?));
        "modifies"
    };
    if it.len() != n {
        return None;
    }
    for arg in it {
        args.push(value(arg)?);
    }
    Some(format!(
        "{frame} {{ {env}.storage().{area}().{method}({}) }}",
        args.join(", ")
    ))
}

fn writes(sig: &Signature, stmts: &[Stmt], items: &[&Item]) -> Option<Vec<String>> {
    let mut rules = vec!["reads {}".into()];
    let mut prior: Vec<(String, &E)> = Vec::new();
    let mut slots = Vec::new();
    for stmt in stmts {
        let Stmt::Expr(E::MethodCall(call), Some(_)) = stmt else {
            return None;
        };
        if stmts.len() == 1 && call.method != "set" {
            rules.push(ttl(sig, call, true)?);
            return Some(rules);
        }
        let (_, area) = storage(sig, call)?;
        if call.method != "set"
            || call.args.len() != 2
            || prior
                .iter()
                .any(|(other, key)| area == *other && !distinct(items, key, &call.args[0]))
        {
            return None;
        }
        let slot = format!("{area}[{}]", key(sig, &call.args[0])?);
        let payload = value(&call.args[1])?;
        rules.push(format!("ensures {{ {slot} == Some({payload}) }}"));
        prior.push((area, &call.args[0]));
        slots.push(slot);
    }
    rules.insert(1, format!("modifies {{ {} }}", slots.join(", ")));
    Some(rules)
}

fn load<'a>(sig: &Signature, access: &'a Method) -> Option<(String, &'a E)> {
    let E::MethodCall(get) = &*access.receiver else {
        return None;
    };
    let (_, area) = storage(sig, get)?;
    if get.method != "get" || get.args.len() != 1 {
        return None;
    }
    Some((area, &get.args[0]))
}

// A prior constructor invocation is not an assumption of the proof.
// Unwrapping a missing ledger entry must reject the call.
fn initialized(sig: &Signature, read: &Method) -> Option<(String, Vec<String>)> {
    if read.method != "unwrap" || !read.args.is_empty() {
        return None;
    }
    let (area, index) = load(sig, read)?;
    let slot = format!("{area}[{}]", key(sig, index)?);
    let rules = vec![
        format!("requires {{ {slot}.is_some() }}"),
        format!("traps_if {{ {slot}.is_none() }}"),
    ];
    Some((slot, rules))
}

fn wasm_hash(ty: &Type) -> bool {
    let Type::Path(p) = ty else { return false };
    let part = &p.path.segments[0];
    let syn::PathArguments::AngleBracketed(args) = &part.arguments else {
        return false;
    };
    p.path.segments.len() == 1
        && part.ident == "BytesN"
        && args.args.len() == 1
        && matches!(&args.args[0], syn::GenericArgument::Const(E::Lit(l))
            if matches!(&l.lit, Lit::Int(n) if n.base10_digits() == "32"))
}

fn copy_if_missing(
    sig: &Signature,
    read: &Method,
    branch: &syn::ExprIf,
    owner: &str,
    items: &[&Item],
) -> Option<String> {
    let (area, old) = load(sig, read)?;
    let E::Unary(not) = &*branch.cond else {
        return None;
    };
    let E::MethodCall(has) = &*not.expr else {
        return None;
    };
    let [Stmt::Expr(E::MethodCall(set), Some(_))] = branch.then_branch.stmts.as_slice() else {
        return None;
    };
    if !matches!(not.op, syn::UnOp::Not(_))
        || branch.else_branch.is_some()
        || has.method != "has"
        || has.args.len() != 1
        || storage(sig, has)?.1 != area
        || set.method != "set"
        || set.args.len() != 2
        || storage(sig, set)?.1 != area
        || id(&set.args[1])? != owner
        || !distinct(items, old, &has.args[0])
    {
        return None;
    }
    let target = variant(&has.args[0])?;
    (target == variant(&set.args[0])?).then(|| format!("{area}[{target}]"))
}

fn lifecycle(
    sig: &Signature,
    local: &syn::Local,
    auth: &Method,
    last: &Stmt,
    items: &[&Item],
) -> Option<Vec<String>> {
    let (name, E::MethodCall(read)) = binding(local)? else {
        return None;
    };
    if !matches!(&local.pat, Pat::Type(t) if named(&t.ty,"Address"))
        || auth.method != "require_auth"
        || !auth.args.is_empty()
        || id(&auth.receiver)? != &name
    {
        return None;
    }
    let (slot, mut rules) = initialized(sig, read)?;
    let mut reads = slot.clone();
    rules.push(format!("requires_auth {{ {slot}.unwrap() }}"));
    rules.push(format!("ensures {{ {slot} == old({slot}) }}"));
    match last {
        Stmt::Expr(E::MethodCall(update), Some(_)) => rules.push(upgrade(sig, update)?),
        Stmt::Expr(E::If(test), _) => {
            let to = copy_if_missing(sig, read, test, &name, items)?;
            reads.push_str(&format!(", {to}"));
            rules.push(format!("modifies {{ {to} }}"));
            rules.push(format!(
                "ensures {{ old({to}).is_some() || {to} == old({slot}) }}"
            ));
            rules.push(format!(
                "ensures {{ old({to}).is_none() || {to} == old({to}) }}"
            ));
        }
        _ => return None,
    }
    rules.insert(0, format!("reads {{ {reads} }}"));
    Some(rules)
}

fn upgrade(sig: &Signature, update: &Method) -> Option<String> {
    let E::MethodCall(deployer) = &*update.receiver else {
        return None;
    };
    let env = id(&deployer.receiver)?;
    if !parameter(sig, env, "Env")
        || deployer.method != "deployer"
        || !deployer.args.is_empty()
        || update.method != "update_current_contract"
        || update.args.len() != 1
    {
        return None;
    }
    let E::Call(exec) = &update.args[0] else {
        return None;
    };
    if variant(&exec.func)? != "ContractExecutable::Wasm" || exec.args.len() != 1 {
        return None;
    }
    let hash = id(&exec.args[0])?;
    if !wasm_hash(parameter_type(sig, hash)?) {
        return None;
    }
    Some(format!(
        "uses {{ {env}.deployer().update_current_contract(ContractExecutable::Wasm({hash})) }}"
    ))
}

fn one(sig: &Signature, tail: &Method) -> Option<Vec<String>> {
    let ty = output(sig)?;
    if tail.method == "unwrap" && named(ty, "u32") {
        let (slot, mut rules) = initialized(sig, tail)?;
        rules.insert(0, format!("reads {{ {slot} }}"));
        rules.push(format!("ensures {{ result == old({slot}).unwrap() }}"));
        return Some(rules);
    }
    if tail.method == "unwrap_or_default" && tail.args.is_empty() {
        let default = if named(ty, "bool") {
            "false"
        } else if named(ty, "u32") {
            "0"
        } else {
            return None;
        };
        let (area, expr) = load(sig, tail)?;
        let slot = format!("{area}[{}]", key(sig, expr)?);
        return Some(vec![
            format!("reads {{ {slot} }}"),
            format!("ensures {{ result == old({slot}).unwrap_or({default}) }}"),
        ]);
    }
    let E::MethodCall(add) = &*tail.receiver else {
        return None;
    };
    if !named(ty, "u32")
        || tail.method != "expect"
        || tail.args.len() != 1
        || !matches!(&tail.args[0], E::Lit(l) if matches!(l.lit, Lit::Str(_)))
        || add.method != "checked_add"
        || add.args.len() != 1
    {
        return None;
    }
    let x = id(&add.receiver)?;
    let y = id(&add.args[0])?;
    if !parameter(sig, x, "u32") || !parameter(sig, y, "u32") {
        return None;
    }
    Some(vec![
        "reads {}".into(),
        format!("requires {{ {x} <= u32::MAX - {y} }}"),
        format!("traps_if {{ {x} > u32::MAX - {y} }}"),
        format!("ensures {{ result == {x} + {y} }}"),
    ])
}

fn forward(sig: &Signature, local: &syn::Local, call: &Method) -> Option<Vec<String>> {
    let (client, E::Call(new)) = binding(local)? else {
        return None;
    };
    let E::Path(constructor) = &*new.func else {
        return None;
    };
    let path = &constructor.path.segments;
    let method = &call.method;
    if id(&call.receiver)? != &client
        || path.len() < 2
        || path[path.len() - 1].ident != "new"
        || !path[path.len() - 2].ident.to_string().ends_with("Client")
        || new.args.len() != 2
        || method.to_string().starts_with("try_")
    {
        return None;
    }
    let env = id(&new.args[0])?;
    let target = id(&new.args[1])?;
    if !parameter(sig, env, "Env")
        || !parameter(sig, target, "Address")
        || !named(output(sig)?, "u32")
    {
        return None;
    }
    let mut args = Vec::new();
    for expr in &call.args {
        let arg = id(expr)?;
        if !parameter(sig, arg, "u32") {
            return None;
        }
        args.push(format!("&{arg}"));
    }
    let constructor = path
        .iter()
        .map(|s| s.ident.to_string())
        .collect::<Vec<_>>()
        .join("::");
    Some(vec![
        "reads {}".into(),
        format!(
            "calls {{ {constructor}(&{env}, &{target}).{method}({}) }}",
            args.join(", ")
        ),
        "ensures { result == response(0) }".into(),
    ])
}

fn published(sig: &Signature, call: &Method, updated: &str) -> Option<String> {
    let E::Struct(event) = &*call.receiver else {
        return None;
    };
    if call.method != "publish"
        || call.args.len() != 1
        || !parameter(sig, id(&call.args[0])?, "Env")
        || event.rest.is_some()
        || event.fields.len() != 1
        || id(&event.fields[0].expr)? != updated
    {
        return None;
    }
    Some(format!("emits {{ {}(result) }}", event.path.get_ident()?))
}

// The sole acceptable guard is a unit increment followed by a checked
// upper bound. Express the success and failure domains *before* the add
// to account for u32::MAX trapping at the increment itself.
fn bounded<'a>(test: &'a syn::ExprIf, updated: &str) -> Option<(String, &'a Method)> {
    let E::Binary(cond) = &*test.cond else {
        return None;
    };
    if !matches!(cond.op, BinOp::Le(_)) || id(&cond.left)? != updated {
        return None;
    }
    let [Stmt::Expr(E::MethodCall(set), Some(_)), Stmt::Expr(E::Call(ok), None)] =
        test.then_branch.stmts.as_slice()
    else {
        return None;
    };
    let E::Block(other) = &*test.else_branch.as_ref()?.1 else {
        return None;
    };
    let [Stmt::Expr(E::Call(err), None)] = other.block.stmts.as_slice() else {
        return None;
    };
    if id(&ok.func)? != "Ok"
        || ok.args.len() != 1
        || id(&ok.args[0])? != updated
        || id(&err.func)? != "Err"
        || err.args.len() != 1
        || variant(&err.args[0]).is_none()
    {
        return None;
    }
    Some((value(&cond.right)?, set))
}

fn counter(sig: &Signature, mut stmts: &[Stmt], allow_log: bool) -> Option<Vec<String>> {
    let mut rules = Vec::new();
    if let [Stmt::Expr(E::MethodCall(auth), Some(_)), rest @ ..] = stmts {
        let owner = id(&auth.receiver)?;
        if !auth.args.is_empty() || !parameter(sig, owner, "Address") {
            return None;
        }
        rules.push(format!("requires_auth {{ {owner} }}"));
        stmts = rest;
    }

    let mut alias = None;
    if let [Stmt::Local(first), Stmt::Local(_), ..] = stmts {
        let (local, expr) = binding(first)?;
        alias = Some((local, key(sig, expr)?));
        stmts = &stmts[1..];
    }
    let [Stmt::Local(local), rest @ ..] = stmts else {
        return None;
    };
    let (name, E::MethodCall(read)) = binding(local)? else {
        return None;
    };
    if !matches!(&local.pat, Pat::Type(t) if named(&t.ty,"u32"))
        || !(read.method == "unwrap_or_default" && read.args.is_empty()
            || read.method == "unwrap_or" && read.args.len() == 1 && value(&read.args[0])? == "0")
    {
        return None;
    }
    let (area, index) = load(sig, read)?;
    let raw_key = key(sig, index)?;
    if name == raw_key {
        return None;
    }
    let resolved = match alias {
        Some((local, expanded)) if local == raw_key => expanded,
        Some(_) => return None,
        None => raw_key.clone(),
    };
    let slot = format!("{area}[{resolved}]");
    let current = format!("{slot}.unwrap_or(0)");
    let old = format!("old({slot}).unwrap_or(0)");
    rules.push(format!("reads {{ {slot} }}"));
    rules.push(format!("modifies {{ {slot} }}"));

    let rest = match rest {
        [Stmt::Macro(m), tail @ ..] if allow_log && m.mac.path.is_ident("log") => tail,
        other => other,
    };
    let [Stmt::Expr(E::Binary(step), Some(_)), tail @ ..] = rest else {
        return None;
    };
    if !matches!(step.op, BinOp::AddAssign(_)) || id(&step.left)? != &name {
        return None;
    }
    let delta = match &*step.right {
        E::Lit(l) if matches!(l.lit, Lit::Int(_)) => value(&step.right)?,
        expr => {
            let arg = id(expr)?;
            if !parameter(sig, arg, "u32") || arg == &name {
                return None;
            }
            arg.to_string()
        }
    };
    let (set, result) = match tail {
        [Stmt::Expr(E::If(test), None)] if delta == "1" => {
            let (limit, set) = bounded(test, &name)?;
            if limit == name {
                return None;
            }
            rules.push(format!("requires {{ {current} < {limit} }}"));
            rules.push(format!("traps_if {{ {current} >= {limit} }}"));
            rules.push("ensures { result.is_ok() }".into());
            (set, "result.unwrap()")
        }
        [Stmt::Expr(E::MethodCall(set), Some(_)), effects @ .., Stmt::Expr(ret, None)]
            if id(ret)? == &name && named(output(sig)?, "u32") =>
        {
            match effects {
                [] => (),
                [Stmt::Expr(E::MethodCall(effect), Some(_))] => {
                    rules.push(if effect.method == "publish" {
                        published(sig, effect, &name)?
                    } else {
                        ttl(sig, effect, false)?
                    })
                }
                _ => return None,
            }
            rules.push(format!("requires {{ {current} <= u32::MAX - {delta} }}"));
            rules.push(format!("traps_if {{ {current} > u32::MAX - {delta} }}"));
            (set, "result")
        }
        _ => return None,
    };
    if set.method != "set"
        || set.args.len() != 2
        || storage(sig, set)?.1 != area
        || key(sig, &set.args[0])? != raw_key
        || id(&set.args[1])? != &name
    {
        return None;
    }
    rules.push(format!("ensures {{ {result} == {old} + {delta} }}"));
    rules.push(format!("ensures {{ {slot} == Some({result}) }}"));
    Some(rules)
}

pub(in crate::migration) fn suggest(
    sig: &Signature,
    block: &syn::Block,
    allow_log: bool,
    items: &[&Item],
) -> Option<Vec<String>> {
    match block.stmts.as_slice() {
        [Stmt::Expr(E::MethodCall(call), None)] => one(sig, call),
        [Stmt::Local(local), Stmt::Expr(E::MethodCall(call), None)] => forward(sig, local, call),
        [Stmt::Local(local), Stmt::Expr(E::MethodCall(auth), Some(_)), last] => {
            lifecycle(sig, local, auth, last, items)
        }
        // SDK log! is typechecked but has no release effect. Don't assume
        // its identity in a source tree that defines its own macros.
        [Stmt::Macro(m)] if allow_log && m.mac.path.is_ident("log") => {
            Some(vec!["reads {}".into()])
        }
        body @ [Stmt::Expr(E::MethodCall(first), Some(_)), ..]
            if first.method != "require_auth" =>
        {
            writes(sig, body, items)
        }
        body => counter(sig, body, allow_log),
    }
    .or_else(|| values::suggest(sig, block, allow_log, items))
}

#[cfg(test)]
#[path = "../../../tests/migration/sdk_shapes.rs"]
mod tests;
