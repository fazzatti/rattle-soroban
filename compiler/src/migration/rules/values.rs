//! Value-returning SDK methods. Only replay projections, constants and
//! constructor fields after matching the whole body and its declarations.
use super::*;
use syn::{Block, ExprStruct, Fields, ImplItem, ItemStruct, Member, Token};

fn pure(value: String) -> Vec<String> {
    vec![
        "reads {}".into(),
        format!("ensures {{ result == {value} }}"),
    ]
}

fn number(expr: &E) -> Option<u32> {
    let E::Lit(lit) = expr else { return None };
    let Lit::Int(n) = &lit.lit else { return None };
    n.base10_parse().ok()
}

fn operand(sig: &Signature, e: &E) -> Option<String> {
    if let Some(n) = number(e) {
        return Some(n.to_string());
    }
    let name = id(e)?;
    parameter(sig, name, "u32").then(|| name.to_string())
}

fn conditional(sig: &Signature, branch: &syn::ExprIf) -> Option<Vec<String>> {
    let E::Block(other) = &*branch.else_branch.as_ref()?.1 else {
        return None;
    };
    let ([Stmt::Expr(yes, None)], [Stmt::Expr(no, None)]) = (
        branch.then_branch.stmts.as_slice(),
        other.block.stmts.as_slice(),
    ) else {
        return None;
    };
    if let Some(flag) = id(&branch.cond) {
        if !parameter(sig, flag, "bool") || !named(output(sig)?, "u32") {
            return None;
        }
        let (a, b) = (operand(sig, yes)?, operand(sig, no)?);
        return Some(pure(format!("if {flag} {{ {a} }} else {{ {b} }}")));
    }
    // A returned contract error aborts the invocation. Do not claim
    // that traps_if establishes which error discriminant was returned.
    let (E::Binary(eq), E::Call(ok), E::Call(err)) = (&*branch.cond, yes, no) else {
        return None;
    };
    let E::Binary(rem) = &*eq.left else {
        return None;
    };
    let arg = id(&rem.left)?;
    let divisor = number(&rem.right)?;
    let residue = number(&eq.right)?;
    if !matches!(eq.op, BinOp::Eq(_))
        || !matches!(rem.op, BinOp::Rem(_))
        || !parameter(sig, arg, "u32")
        || divisor < 2
        || residue >= divisor
        || id(&ok.func)? != "Ok"
        || ok.args.len() != 1
        || id(&ok.args[0])? != arg
        || id(&err.func)? != "Err"
        || err.args.len() != 1
        || variant(&err.args[0]).is_none()
    {
        return None;
    }
    Some(vec![
        "reads {}".into(),
        format!("requires {{ {arg} % {divisor} == {residue} }}"),
        format!("traps_if {{ {arg} % {divisor} != {residue} }}"),
        "ensures { result.is_ok() }".into(),
        format!("ensures {{ result.unwrap() == {arg} }}"),
    ])
}

fn field(expr: &E, base: &str) -> Option<String> {
    let E::Field(access) = expr else { return None };
    let Member::Named(name) = &access.member else {
        return None;
    };
    (id(&access.base)? == base).then(|| name.to_string())
}

fn vector(sig: &Signature, m: &syn::ExprMacro) -> Option<Vec<String>> {
    if !m.mac.path.is_ident("vec") {
        return None;
    }
    let args = m
        .mac
        .parse_body_with(syn::punctuated::Punctuated::<E, Token![,]>::parse_terminated)
        .ok()?;
    let mut entries = args.iter();
    if !parameter(sig, id(entries.next()?)?, "Env") {
        return None;
    }
    let mut rules = vec![
        "reads {}".into(),
        format!("ensures {{ result.len() == {} }}", entries.len()),
    ];
    for (i, item) in entries.enumerate() {
        let text = match item {
            E::Macro(symbol) if symbol.mac.path.is_ident("symbol_short") => {
                let s = symbol.mac.parse_body::<syn::LitStr>().ok()?;
                format!("symbol_short!({:?})", s.value())
            }
            E::Field(f) => {
                let base = id(&f.base)?;
                parameter_type(sig, base)?;
                format!("{base}.{}", field(item, &base.to_string())?)
            }
            _ => value(item)?,
        };
        rules.push(format!("ensures {{ result.get_unchecked({i}) == {text} }}"));
    }
    Some(rules)
}

// The order of a struct initializer need not be its declaration order.
// Use the latter for events. Never assume an omitted field or a ..base.
fn declaration<'a>(items: &[&'a Item], literal: &ExprStruct, tag: &str) -> Option<&'a ItemStruct> {
    let name = literal.path.get_ident()?;
    let mut matches = items.iter().filter_map(|item| match item {
        Item::Struct(s) if s.ident == *name => Some(s),
        _ => None,
    });
    let ty = matches.next()?;
    (matches.next().is_none()
        && ty.attrs.iter().any(|a| a.path().is_ident(tag))
        && matches!(ty.fields, Fields::Named(_))
        && literal.rest.is_none()
        && ty.fields.len() == literal.fields.len())
    .then_some(ty)
}

fn input(e: &E) -> Option<&Ident> {
    match bare(e) {
        E::MethodCall(m) if m.method == "clone" && m.args.is_empty() => id(&m.receiver),
        e => id(e),
    }
}

fn publication(
    sig: &Signature,
    auth: &Method,
    call: &Method,
    result: &E,
    items: &[&Item],
) -> Option<Vec<String>> {
    let owner = id(&auth.receiver)?;
    let E::Struct(event) = &*call.receiver else {
        return None;
    };
    if auth.method != "require_auth"
        || !auth.args.is_empty()
        || !parameter(sig, owner, "Address")
        || id(result)? != owner
        || call.method != "publish"
        || call.args.len() != 1
        || !parameter(sig, id(&call.args[0])?, "Env")
    {
        return None;
    }
    let ty = declaration(items, event, "contractevent")?;
    let mut args = Vec::new();
    for member in &ty.fields {
        let name = member.ident.as_ref()?;
        let arg = event
            .fields
            .iter()
            .find(|v| matches!(&v.member, Member::Named(id) if id == name))?;
        let value = input(&arg.expr)?;
        parameter_type(sig, value)?;
        args.push(value.to_string());
    }
    Some(vec![
        "reads {}".into(),
        format!("requires_auth {{ {owner} }}"),
        format!("emits {{ {}({}) }}", ty.ident, args.join(", ")),
        format!("ensures {{ result == {owner} }}"),
    ])
}

struct Getter<'a> {
    slot: String,
    initial: String,
    record: &'a ItemStruct,
}

fn getter<'a>(sig: &Signature, read: &Method, items: &[&'a Item]) -> Option<Getter<'a>> {
    if read.method != "unwrap_or" || read.args.len() != 1 {
        return None;
    }
    let E::Struct(literal) = &read.args[0] else {
        return None;
    };
    let record = declaration(items, literal, "contracttype")?;
    if !named(output(sig)?, &record.ident.to_string()) {
        return None;
    }
    let (area, index) = load(sig, read)?;
    let slot = format!("{area}[{}]", key(sig, index)?);
    let mut defaults = Vec::new();
    for member in &literal.fields {
        let Member::Named(name) = &member.member else {
            return None;
        };
        let E::Lit(_) = &member.expr else { return None };
        defaults.push(format!("{name}: {}", value(&member.expr)?));
    }
    let initial = format!("{} {{ {} }}", record.ident, defaults.join(", "));
    Some(Getter {
        slot,
        initial,
        record,
    })
}

fn associated<'a>(items: &[&'a Item], sig: &Signature, expr: &E) -> Option<Getter<'a>> {
    let E::Call(call) = expr else { return None };
    let (owner, name) = tag(&call.func)?;
    if owner != "Self" || call.args.len() != 1 || !parameter(sig, input(&call.args[0])?, "Env") {
        return None;
    }
    // Resolve within the very same impl, not an unrelated getter in a
    // sibling module. The source pass borrows both sig and items in place.
    let methods = items.iter().find_map(|item| match item {
        Item::Impl(i)
            if i.items
                .iter()
                .any(|m| matches!(m, ImplItem::Fn(f) if std::ptr::eq(&f.sig, sig))) =>
        {
            Some(&i.items)
        }
        _ => None,
    })?;
    let f = methods.iter().find_map(|m| match m {
        ImplItem::Fn(f) if f.sig.ident == *name => Some(f),
        _ => None,
    })?;
    let [Stmt::Expr(E::MethodCall(read), None)] = f.block.stmts.as_slice() else {
        return None;
    };
    getter(&f.sig, read, items)
}

fn update(sig: &Signature, stmts: &[Stmt], items: &[&Item]) -> Option<Vec<String>> {
    let [Stmt::Local(local), Stmt::Expr(E::Binary(add), Some(_)), Stmt::Expr(E::Assign(save), Some(_)), Stmt::Expr(E::MethodCall(write), Some(_)), Stmt::Expr(tail, None)] =
        stmts
    else {
        return None;
    };
    let (state, init) = binding(local)?;
    let Getter {
        slot,
        initial,
        record,
    } = associated(items, sig, init)?;
    let total = field(&add.left, &state)?;
    let latest = field(&save.left, &state)?;
    let delta = id(&add.right)?;
    if record.fields.len() != 2
        || record.fields.iter().any(|f| !named(&f.ty, "u32"))
        || total == latest
        || !matches!(add.op, BinOp::AddAssign(_))
        || !parameter(sig, delta, "u32")
        || id(&save.right)? != delta
        || field(tail, &state)? != total
        || write.method != "set"
        || write.args.len() != 2
        || id(&write.args[1])? != &state
        || format!("{}[{}]", storage(sig, write)?.1, key(sig, &write.args[0])?) != slot
    {
        return None;
    }
    let current = format!("{slot}.unwrap_or({initial}).{total}");
    Some(vec![
        format!("reads {{ {slot} }}"),
        format!("modifies {{ {slot} }}"),
        format!("requires {{ {current} <= u32::MAX - {delta} }}"),
        format!("traps_if {{ {current} > u32::MAX - {delta} }}"),
        format!("ensures {{ result == old({slot}).unwrap_or({initial}).{total} + {delta} }}"),
        format!(
            "ensures {{ {slot} == Some({} {{ {total}: result, {latest}: {delta} }}) }}",
            record.ident
        ),
    ])
}

fn literal_key(items: &[&Item], key: &E) -> Option<String> {
    let name = id(key)?;
    let mut matches = items.iter().filter_map(|item| match item {
        Item::Const(c) if c.ident == *name && named(&c.ty, "Symbol") => Some(c),
        _ => None,
    });
    let E::Macro(m) = &*matches.next()?.expr else {
        return None;
    };
    if matches.next().is_some() || !m.mac.path.is_ident("symbol_short") {
        return None;
    }
    Some(m.mac.parse_body::<syn::LitStr>().ok()?.value())
}

// The client supplies a boolean reply only after the call. It cannot be
// a precondition. Every successful invocation must have observed false.
fn gated(sig: &Signature, stmts: &[Stmt], items: &[&Item]) -> Option<Vec<String>> {
    let [Stmt::Local(address), Stmt::Local(client), Stmt::Expr(E::If(test), _), Stmt::Local(value), Stmt::Expr(E::Binary(step), Some(_)), Stmt::Expr(E::MethodCall(set), Some(_)), Stmt::Expr(E::MethodCall(extend), Some(_)), Stmt::Expr(E::Call(ok), None)] =
        stmts
    else {
        return None;
    };
    let (target, E::MethodCall(read)) = binding(address)? else {
        return None;
    };
    let (peer, E::Call(new)) = binding(client)? else {
        return None;
    };
    let (name, E::MethodCall(get)) = binding(value)? else {
        return None;
    };
    let (ty, constructor) = tag(&new.func)?;
    let env = id(new.args.first()?)?;
    let E::MethodCall(guard) = &*test.cond else {
        return None;
    };
    let [Stmt::Expr(E::Return(fail), _)] = test.then_branch.stmts.as_slice() else {
        return None;
    };
    let E::Call(err) = fail.expr.as_deref()? else {
        return None;
    };
    if !matches!(&address.pat, Pat::Type(t) if named(&t.ty, "Address"))
        || !matches!(&value.pat, Pat::Type(t) if named(&t.ty, "u32"))
        || !ty.to_string().ends_with("Client")
        || constructor != "new"
        || new.args.len() != 2
        || !parameter(sig, env, "Env")
        || id(&new.args[1])? != &target
        || id(&guard.receiver)? != &peer
        || !guard.args.is_empty()
        || guard.method.to_string().starts_with("try_")
        || test.else_branch.is_some()
        || id(&err.func)? != "Err"
        || err.args.len() != 1
        || variant(&err.args[0]).is_none()
        || get.method != "unwrap_or"
        || get.args.len() != 1
        || number(&get.args[0])? != 0
        || !matches!(step.op, BinOp::AddAssign(_))
        || id(&step.left)? != &name
        || set.method != "set"
        || set.args.len() != 2
        || id(&set.args[1])? != &name
        || id(&ok.func)? != "Ok"
        || ok.args.len() != 1
        || id(&ok.args[0])? != &name
    {
        return None;
    }
    let delta = number(&step.right)?;
    let (source, _) = initialized(sig, read)?;
    let (area, index) = load(sig, get)?;
    let slot = format!("{area}[{}]", id(index)?);
    let (src_area, src_key) = load(sig, read)?;
    if delta == 0
        || area != "instance"
        || src_area != area
        || storage(sig, set)?.1 != area
        || id(&set.args[0])? != id(index)?
        || literal_key(items, src_key)? == literal_key(items, index)?
    {
        return None;
    }
    Some(vec![
        format!("reads {{ {source}, {slot} }}"),
        format!("modifies {{ {slot} }}"),
        format!(
            "calls {{ {ty}::new(&{env}, &{source}.unwrap()).{}() }}",
            guard.method
        ),
        ttl(sig, extend, false)?,
        format!("traps_if {{ {source}.is_none() || {slot}.unwrap_or(0) > u32::MAX - {delta} }}"),
        "ensures { !response(0) }".into(),
        "ensures { result.is_ok() }".into(),
        format!("ensures {{ result.unwrap() == old({slot}).unwrap_or(0) + {delta} }}"),
        format!("ensures {{ {slot} == Some(result.unwrap()) }}"),
        format!("ensures {{ {source} == old({source}) }}"),
    ])
}

pub(super) fn suggest(
    sig: &Signature,
    block: &Block,
    allow_macros: bool,
    items: &[&Item],
) -> Option<Vec<String>> {
    match block.stmts.as_slice() {
        [Stmt::Expr(E::MethodCall(call), None)] => {
            let Getter { slot, initial, .. } = getter(sig, call, items)?;
            Some(vec![
                format!("reads {{ {slot} }}"),
                format!("ensures {{ result == old({slot}).unwrap_or({initial}) }}"),
            ])
        }
        [Stmt::Expr(E::Unary(not), None)] if matches!(not.op, syn::UnOp::Not(_)) => {
            let flag = id(&not.expr)?;
            parameter(sig, flag, "bool").then(|| pure(format!("!{flag}")))
        }
        [Stmt::Expr(E::Call(c), None)]
            if c.args.is_empty()
                && variant(&c.func)? == "Val::default"
                && named(output(sig)?, "Val") =>
        {
            Some(vec![
                "reads {}".into(),
                "ensures { result.is_void() }".into(),
            ])
        }
        [Stmt::Expr(E::If(branch), None)] => conditional(sig, branch),
        [Stmt::Expr(E::Macro(m), None)] if allow_macros => vector(sig, m),
        [Stmt::Expr(E::MethodCall(auth), Some(_)), Stmt::Expr(E::MethodCall(publish), Some(_)), Stmt::Expr(ret, None)] => {
            publication(sig, auth, publish, ret, items)
        }
        body if allow_macros && body.len() == 8 => gated(sig, body, items),
        body => update(sig, body, items),
    }
}

#[cfg(test)]
#[path = "../../../tests/migration/value_shapes.rs"]
mod tests;
