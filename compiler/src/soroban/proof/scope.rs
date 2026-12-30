//! Select obligations, never executable code. Follow both sides of branches
//! and every local call, including views used only in a specification.
use super::*;
use std::collections::VecDeque;

pub(in crate::soroban) struct Plan<'a> {
    pub entries: Vec<&'a Method>,
    pub calls: Vec<crate::Callees>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Link<'a> {
    Local(&'a str),
    External(Option<&'a str>),
}

fn links<'a>(code: &'a [Step], out: &mut BTreeSet<Link<'a>>) {
    for step in code {
        match step {
            Step::Invoke(id) => {
                out.insert(Link::Local(id));
            }
            Step::Call(Call {
                op: Op::External(call),
                ..
            }) => {
                out.insert(Link::External(call.method.as_deref()));
            }
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                links(a, out);
                links(b, out);
            }
            Step::Block(code) | Step::Old(code) => links(code, out),
            _ => {}
        }
    }
}

fn dependencies(m: &Method) -> BTreeSet<Link<'_>> {
    let mut out = BTreeSet::new();
    links(&m.code, &mut out);
    for rule in m
        .rules
        .iter()
        .chain(m.iteration.iter().flat_map(|i| &i.rules))
        .chain(
            m.iteration
                .iter()
                .filter_map(|i| i.next.as_deref())
                .flat_map(|i| &i.rules),
        )
    {
        links(&rule.condition, &mut out);
        for effect in &rule.effects {
            links(&effect.when, &mut out);
            links(&effect.args, &mut out);
        }
        for limit in &rule.limits {
            links(limit, &mut out);
        }
    }
    out
}

// An inlined private method can still be named by a view in a rule
// or by an induction source that does not execute in the guest.
pub(in crate::soroban) fn keep_referenced(p: &Program, retired: &mut BTreeSet<String>) {
    for method in &p.methods {
        let mut used = dependencies(method);
        if let Some(original) = &method.sum_source {
            links(original, &mut used);
        }
        for link in used {
            if let Link::Local(id) = link {
                retired.remove(id);
            }
        }
    }
}

pub(in crate::soroban) fn plan<'a>(p: &'a Program, target: Option<&str>) -> Res<Plan<'a>> {
    let Some(name) = target else {
        return Ok(Plan {
            entries: exports(p).collect(),
            calls: vec![],
        });
    };
    let root = exports(p)
        .find(|m| m.name == name)
        .ok_or_else(|| crate::unknown_entry(name))?;
    let methods = p
        .methods
        .iter()
        .map(|m| (m.name.as_str(), m))
        .collect::<BTreeMap<_, _>>();
    let mut queue = VecDeque::from([root]);
    let mut seen = BTreeSet::from([root.name.as_str()]);
    let mut entries = vec![];
    let mut calls = vec![];
    while let Some(m) = queue.pop_front() {
        if p.defs.functions[&m.name].public {
            entries.push(m);
        }
        let links = dependencies(m);
        if links.is_empty() {
            continue;
        }
        let mut group = crate::Callees {
            caller: m.name.clone(),
            ..Default::default()
        };
        for link in links {
            match link {
                Link::Local(id) => {
                    if seen.insert(id) {
                        queue.push_back(methods[id]);
                    }
                    if p.defs.functions[id].public {
                        group.entries.push(id.to_owned());
                    } else {
                        group.helpers.push(id.to_owned());
                    }
                }
                Link::External(id) => {
                    group.external.push(id.unwrap_or("dynamic call").to_owned());
                }
            }
        }
        calls.push(group);
    }
    Ok(Plan { entries, calls })
}
