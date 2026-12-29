//! Deterministic readings of common Soroban proof syntax. Preserve all
//! operands, bounds and defaults. Decline unfamiliar shapes instead of guessing.
use syn::{spanned::Spanned, BinOp, Expr as E};

pub(super) fn summary(kind: &str, entries: &[E]) -> Option<String> {
    match (kind, entries) {
        ("reads" | "modifies", _) => frame(kind, entries),
        ("requires" | "ensures", [e]) => predicate(e, false),
        ("cover", [e]) => Some(format!(
            "Must be possible to succeed when {}",
            predicate(e, true)?
        )),
        ("traps_if", [e]) => Some(format!("Must fail if {}", predicate(e, true)?)),
        ("uses", []) => Some("No restricted host calls allowed".into()),
        _ => {
            let (verb, noun) = match kind {
                "emits" => ("Must emit", "events"),
                "calls" => ("Must call", "external calls"),
                "requires_auth" => ("Must request authorization from", "authorization requests"),
                "validates" => ("Must check the signature with", "signature checks"),
                "authorizes" => ("Must authorize with", "nested authorizations"),
                "uses" => ("May use only", "host operations"),
                _ => return None,
            };
            match entries {
                [e] => effect(kind, verb, e),
                [_, _, ..] if kind != "uses" => {
                    Some(format!("Requires the listed {noun} in order"))
                }
                _ => None,
            }
        }
    }
}

fn text(e: &E) -> Option<String> {
    let s = e.span().source_text()?;
    (!s.contains("/*") && !s.contains("//") && !s.contains(['\n', '\r'])).then_some(s)
}

fn entry(e: &E) -> Option<(String, String)> {
    let E::Index(i) = e else { return None };
    let store = text(&i.expr)?;
    matches!(store.as_str(), "instance" | "temporary" | "persistent")
        .then_some((store, text(&i.index)?))
}

fn frame(kind: &str, entries: &[E]) -> Option<String> {
    let read = kind == "reads";
    if entries.is_empty() {
        let noun = if read { "reads" } else { "changes" };
        return Some(format!("No storage {noun} allowed"));
    }
    if !read
        && matches!(entries,[E::MethodCall(m)] if m.method == "extend_ttl" || m.method == "extend_ttl_with_limits")
    {
        return Some("May only extend this entry’s lifetime with these arguments".into());
    }
    let (verb, prep) = if read {
        ("read", "from")
    } else {
        ("change", "in")
    };
    if let Some((store, key)) = entry(&entries[0]) {
        let keys = match entries {
            [_] => key,
            [_, second] => {
                let (other, name) = entry(second)?;
                if store != other {
                    return Some(format!(
                        "May {verb} only {key} in {store} and {name} in {other}"
                    ));
                }
                format!("{key} and {name}")
            }
            _ => return Some(format!("May {verb} only the listed storage entries")),
        };
        return Some(format!("May {verb} only {keys} {prep} {store} storage"));
    }
    match entries {
        [e @ (E::Path(_) | E::Index(_))] => Some(format!(
            "May {verb} only {}{key}",
            if read { "from " } else { "" },
            key = text(e)?
        )),
        _ => None,
    }
}

fn effect(kind: &str, verb: &str, e: &E) -> Option<String> {
    if let E::If(branch) = e {
        let [syn::Stmt::Expr(action, _)] = branch.then_branch.stmts.as_slice() else {
            return None;
        };
        if branch.else_branch.is_some() {
            return None;
        }
        return Some(format!(
            "{} if {}",
            effect(kind, verb, action)?,
            predicate(&branch.cond, true)?
        ));
    }
    if !matches!(e, E::Path(_) | E::Call(_) | E::MethodCall(_) | E::Field(_)) {
        return None;
    }
    if kind == "requires_auth" {
        if let E::MethodCall(m) = e {
            if m.method == "unwrap" && m.args.is_empty() {
                let (domain, key) = entry(&m.receiver)?;
                return Some(format!(
                    "Must request authorization from {key} in {domain} storage"
                ));
            }
            if m.method == "require_auth_for_args" && m.args.len() == 1 {
                return Some(format!(
                    "Must request authorization from {} for {}",
                    text(&m.receiver)?,
                    text(&m.args[0])?
                ));
            }
        }
    }
    if let ("emits", E::Call(c)) = (kind, e) {
        if c.args.len() == 1 && text(&c.args[0])? == "result" {
            return Some(format!(
                "Must emit {} with the returned value",
                text(&c.func)?
            ));
        }
    }
    Some(format!("{verb} {}", text(e)?))
}

fn value(e: &E) -> Option<String> {
    match e {
        E::Path(_) | E::Lit(_) | E::Field(_) | E::Unary(_) => text(e),
        E::Paren(p) => Some(format!("({})", value(&p.expr)?)),
        E::Index(_) => match entry(e) {
            Some((store, key)) if store == "instance" => Some(key),
            _ => text(e),
        },
        E::Call(c) if text(&c.func)? == "old" && c.args.len() == 1 => {
            let what = value(&c.args[0])?;
            if entry(&c.args[0]).is_some() {
                Some(format!("the previous value at {what}"))
            } else {
                Some(format!("the previous {what}"))
            }
        }
        E::MethodCall(m) if m.method == "unwrap_or" && m.args.len() == 1 => Some(format!(
            "{} ({} if absent)",
            value(&m.receiver)?,
            value(&m.args[0])?
        )),
        E::MethodCall(_) | E::Call(_) | E::Cast(_) => text(e),
        E::Binary(b) => {
            let op = match b.op {
                BinOp::Add(_) => "+",
                BinOp::Sub(_) => "-",
                BinOp::Mul(_) => "×",
                _ => return None,
            };
            Some(format!("{} {op} {}", value(&b.left)?, value(&b.right)?))
        }
        _ => None,
    }
}

fn relation(op: &BinOp) -> Option<&'static str> {
    match op {
        BinOp::Eq(_) => Some("equal to"),
        BinOp::Ne(_) => Some("different from"),
        BinOp::Lt(_) => Some("less than"),
        BinOp::Le(_) => Some("at most"),
        BinOp::Gt(_) => Some("greater than"),
        BinOp::Ge(_) => Some("at least"),
        _ => None,
    }
}

fn predicate(e: &E, trap: bool) -> Option<String> {
    let link = if trap { "is" } else { "must be" };
    match e {
        E::Paren(p) => predicate(&p.expr, trap),
        E::Path(_) => Some(format!("{} {link} true", text(e)?)),
        E::MethodCall(m)
            if m.args.is_empty() && (m.method == "is_some" || m.method == "is_none") =>
        {
            let state = if m.method == "is_some" {
                "present"
            } else {
                "absent"
            };
            Some(format!("{} {link} {state}", value(&m.receiver)?))
        }
        E::Binary(b) if matches!(b.op, BinOp::And(_)) => {
            if let (E::Binary(a), E::Binary(z)) = (&*b.left, &*b.right) {
                if matches!(*a.left, E::Path(_)) && text(&a.left)? == text(&z.left)? {
                    return Some(format!(
                        "{} {link} {} {} and {} {}",
                        value(&a.left)?,
                        relation(&a.op)?,
                        value(&a.right)?,
                        relation(&z.op)?,
                        value(&z.right)?
                    ));
                }
            }
            Some(format!(
                "{} and {}",
                predicate(&b.left, trap)?,
                predicate(&b.right, trap)?
            ))
        }
        E::Binary(b) => {
            let subject = value(&b.left)?;
            if let (BinOp::Eq(_), E::Call(call)) = (&b.op, &*b.right) {
                if matches!(*b.left, E::Index(_))
                    && text(&call.func)? == "Some"
                    && call.args.len() == 1
                {
                    let item = value(&call.args[0])?;
                    let what = if item == "result" {
                        "the returned value"
                    } else {
                        &item
                    };
                    let verb = if trap { "holds" } else { "must hold" };
                    return Some(format!("{subject} {verb} {what}"));
                }
            }
            let target = value(&b.right)?;
            let phrase = relation(&b.op)?;
            if !trap && subject == "result" {
                return Some(match b.op {
                    BinOp::Eq(_) => format!("Must return {target}"),
                    BinOp::Gt(_) => format!("Must return more than {target}"),
                    _ => format!("The result must be {phrase} {target}"),
                });
            }
            Some(format!("{subject} {link} {phrase} {target}"))
        }
        _ => None,
    }
}

// In a checked buffer we can also rely on the type of each operand.
// Keep both the permission and the iteration range visible for loop rules.
pub(super) fn detail(rule: &crate::structure::Clause, entries: &[E]) -> Option<String> {
    let kind = rule.name;
    let [e] = entries else { return None };
    if let E::ForLoop(f) = e {
        let action = if kind == "ensures" {
            "Must hold"
        } else {
            rule.scope
        };
        return Some(format!(
            "{action} for each {} in {}",
            f.pat.span().source_text()?,
            text(&f.expr)?
        ));
    }
    match kind {
        "traps_if" => Some(format!("Must fail if {}", fact(e)?)),
        "ensures" | "requires" => match e {
            E::Binary(b) if matches!(b.op, BinOp::Or(_)) => {
                // A || B requires B only when A is false.
                if let (Some(exception), Some(rule)) = (fact(&b.left), predicate(&b.right, false)) {
                    if let E::Binary(test) = &*b.left {
                        if matches!(test.op, BinOp::Ne(_)) {
                            return Some(format!(
                                "{rule} when {} equals {}",
                                value(&test.left)?,
                                value(&test.right)?
                            ));
                        }
                    }
                    return Some(format!("{rule} unless {exception}"));
                }
                let when = if kind == "requires" {
                    "on entry"
                } else {
                    "on return"
                };
                Some(format!(
                    "At least one of these alternatives must hold {when}"
                ))
            }
            E::Binary(b) if matches!(b.op, BinOp::And(_)) => Some(format!(
                "{} and {}",
                obligation(&b.left)?,
                obligation(&b.right)?
            )),
            _ => boolean(e, "must be"),
        },
        "calls" => {
            let E::Call(c) = e else { return None };
            Some(format!(
                "Must call {} with the specified arguments",
                text(&c.func)?
            ))
        }
        _ => None,
    }
}

fn boolean(e: &E, link: &str) -> Option<String> {
    let (expr, positive) = match e {
        E::Unary(u) if matches!(u.op, syn::UnOp::Not(_)) => (&*u.expr, false),
        E::MethodCall(_) | E::Call(_) | E::Index(_) => (e, true),
        _ => return None,
    };
    if let E::MethodCall(m) = expr {
        if m.method == "has" && matches!(*m.receiver, E::Path(_)) {
            let key = match m.args.first() {
                Some(arg) if m.args.len() == 1 => format!("[{}]", text(arg)?),
                None => String::new(),
                _ => return None,
            };
            let state = if positive { "present" } else { "absent" };
            return Some(format!("{}{key} {link} {state}", text(&m.receiver)?));
        }
    }
    Some(format!("{} {link} {positive}", text(expr)?))
}

fn obligation(e: &E) -> Option<String> {
    predicate(e, false).or_else(|| boolean(e, "must be"))
}

// Preserve explicit grouping when a trigger combines alternatives and
// simultaneous requirements. Never paraphrase A || B as two obligations.
fn fact(e: &E) -> Option<String> {
    match e {
        E::Paren(p) => Some(format!("({})", fact(&p.expr)?)),
        E::Binary(b) if matches!(b.op, BinOp::Or(_)) => {
            Some(format!("{} or {}", fact(&b.left)?, fact(&b.right)?))
        }
        E::Binary(b) if matches!(b.op, BinOp::And(_)) => {
            Some(format!("{} and {}", fact(&b.left)?, fact(&b.right)?))
        }
        _ => predicate(e, true).or_else(|| boolean(e, "is")),
    }
}
