//! Lower the successful numeric execution to Rattle's Rust dialect. Soroban
//! host effects, presence, bad Val tags and trapping calls belong to the
//! independent check over the optimized Wasm.
use crate::compiler::{Function, Op, Output, Program};
use crate::spec::{Clause, Kind, Term};
use crate::verifier::Contract;
use std::collections::BTreeSet;
use std::fmt::Write;

fn proposition(clause: &Clause, args: &[String]) -> String {
    let sum = |terms: &[Term]| {
        terms
            .iter()
            .map(|term| match term {
                Term::Literal(n) => n.to_string(),
                Term::Old(k) => format!("slot_{k}.old"),
                Term::Name(n) if n == "result" => n.clone(),
                Term::Name(n) if args.contains(n) => format!("arg_{n}"),
                Term::Name(k) if clause.kind == Kind::Requires => format!("slot_{k}.old"),
                Term::Name(k) => format!("slot_{k}.new"),
            })
            .collect::<Vec<_>>()
            .join(" + ")
    };
    let left = sum(&clause.left);
    let right = sum(&clause.right);
    use crate::spec::Comparison;
    match clause.op {
        Comparison::Eq => format!("{left} ≡ {right}"),
        Comparison::Ne => format!("({left} < {right}) ⊎ ({right} < {left})"),
        Comparison::Lt => format!("{left} < {right}"),
        Comparison::Gt => format!("{right} < {left}"),
        Comparison::Le => format!("{left} ≤ {right}"),
        Comparison::Ge => format!("{right} ≤ {left}"),
    }
}

fn method(out: &mut String, f: &Function, spec: &Contract) {
    let mut parameters: Vec<_> = f.args.iter().map(|arg| format!("arg_{arg}: u32")).collect();
    // old(k) is zero when absent. Only nonzero fallbacks need to distinguish
    // absence from a stored zero. Writes make subsequent reads present.
    let mut presence = BTreeSet::new();
    for key in &spec.keys {
        parameters.push(format!("slot_{key}: &mut u32"));
        if f.body
            .iter()
            .any(|op| matches!(op, Op::Read(k, n) if k == key && *n != 0))
        {
            parameters.push(format!("present_{key}: u32"));
            presence.insert(key);
        }
    }
    writeln!(
        out,
        "\n#[total]\npub fn method_{}({}) -> u32",
        f.name,
        parameters.join(", ")
    )
    .unwrap();
    for k in &presence {
        writeln!(out, "    requires {{ present_{k} ≡ 0 → slot_{k}.old ≡ 0 }}").unwrap();
    }
    for kind in [Kind::Requires, Kind::Ensures] {
        let keyword = if kind == Kind::Requires {
            "requires"
        } else {
            "ensures"
        };
        for clause in f.clauses.iter().filter(|c| c.kind == kind) {
            writeln!(out, "    {keyword} {{ {} }}", proposition(clause, &f.args)).unwrap();
        }
    }
    out.push_str("{\n");
    let mut stack = Vec::new();
    for op in &f.body {
        match op {
            Op::Const(n) => stack.push(n.to_string()),
            Op::Load(i) => stack.push(match f.args.get(*i as usize) {
                Some(arg) => format!("arg_{arg}"),
                None => format!("v{i}"),
            }),
            Op::Read(k, n) if *n != 0 && presence.contains(k) => {
                stack.push(format!(
                    "(if present_{k} == 0 {{ {n} }} else {{ *slot_{k} }})"
                ));
            }
            Op::Read(k, _) => stack.push(format!("*slot_{k}")),
            Op::Add => {
                let right = stack.pop().unwrap();
                let left = stack.pop().unwrap();
                stack.push(format!("({left} + {right})"));
            }
            Op::Bind(i) => writeln!(out, "    let v{i}: u32 = {};", stack.pop().unwrap()).unwrap(),
            Op::Store(k) => {
                writeln!(out, "    *slot_{k} = {};", stack.pop().unwrap()).unwrap();
                presence.remove(k);
            }
            // Evaluate the payload, including any checked arithmetic.
            Op::Emit(_) => writeln!(out, "    let _: u32 = {};", stack.pop().unwrap()).unwrap(),
            Op::RequireAuth(_) => {}
        }
    }
    writeln!(out, "    {}\n}}", stack.pop().unwrap()).unwrap();
    debug_assert!(stack.is_empty());
}

pub(crate) fn source(
    program: &Program,
    checks: &[Contract],
    original: &str,
    target: Option<&str>,
) -> Result<String, String> {
    let selected = target
        .map(|name| {
            program
                .0
                .iter()
                .position(|f| f.name == name)
                .ok_or_else(|| crate::unknown_entry(name))
        })
        .transpose()?;
    if program.0[0].native {
        let Some(index) = selected else {
            return Ok(original.to_owned());
        };
        // The parsed plain dialect permits only its inner attribute and
        // one #[total] per item. Keep the original glyphs and comments.
        let mut offset = 0;
        let mut starts = rustc_lexer::tokenize(original).filter_map(|token| {
            let start = offset;
            offset += token.len;
            (token.kind == rustc_lexer::TokenKind::Pound).then_some(start)
        });
        let start = starts.nth(index + 1).unwrap();
        let end = starts.next().unwrap_or(original.len());
        return Ok(format!("#![dialect(Rust)]\n{}", &original[start..end]));
    }
    let mut out = String::from("#![dialect(Rust)]\n");
    let mut numeric = false;
    for (f, spec) in program.0.iter().zip(checks) {
        if target.is_none_or(|name| name == f.name) && matches!(f.output, Output::U32) {
            method(&mut out, f, spec);
            numeric = true;
        }
    }
    if !numeric {
        return Err("Rattle verification needs at least one u32 method".into());
    }
    Ok(out)
}
