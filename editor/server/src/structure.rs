//! The Rattle grammar places a list of specifications between a function
//! signature and its body. Keep those regions separate even during an edit.
use crate::source::Source;
use serde_json::{json, Value};
use std::ops::Range;

// Completion, hover and compact explanations share the same rule vocabulary.
pub struct Clause {
    pub name: &'static str,
    pub scope: &'static str,
    pub help: &'static str,
}

pub const CLAUSES: &[Clause] = &[
    Clause {
        name: "apply",
        scope: "Applies the named group of conditions here",
        help: "Include a named group of verification conditions here. The compiler checks all its clauses in this method and adds no runtime call.",
    },
    Clause {
        name: "cover",
        scope: "Require a feasible execution for this case",
        help: "Require a feasible success under all preconditions and guards, or add => Error::Case to witness the first refusal. Each case has its own witness.",
    },
    Clause {
        name: "rejects",
        scope: "Each case must return its stated first contract error",
        help: "Write disjoint entry predicates followed by => Error::Case. Each must be reachable. With requires, account for the entire input domain.",
    },
    Clause {
        name: "renews",
        scope: "Must request these lifetime extensions in order",
        help: "Require exact keyed extension requests on successful paths. Use live_until(entry) for the inclusive final ledger.",
    },
    Clause {
        name: "requires",
        scope: "The method must succeed in the joint entry domain",
        help: "Precondition. Describes the domain where the method must succeed. It does not add a runtime guard.",
    },
    Clause {
        name: "ensures",
        scope: "Must hold on every successful return in the proof domain",
        help: "Postcondition. Must hold on every successful return in the stated domain. Use result for the return value and old(…) for the pre-state.",
    },
    Clause {
        name: "reads",
        scope: "May read only the listed storage entries",
        help: "Restricts storage reads to the listed entries. An empty list forbids reads. Omitting the clause permits reads.",
    },
    Clause {
        name: "modifies",
        scope: "May change only the listed storage entries",
        help: "Restricts writes, removals and lifetime changes to the listed entries. Omitting the clause forbids changes.",
    },
    Clause {
        name: "requires_auth",
        scope: "Must request the specified authorization before any effects",
        help: "Requires an authorization request from each listed address before effects. Call require_auth or require_auth_for_args in the implementation.",
    },
    Clause {
        name: "emits",
        scope: "Must emit the specified events with these values",
        help: "Requires the specified events, with their field values in declaration order.",
    },
    Clause {
        name: "calls",
        scope: "Must make the specified calls with these arguments",
        help: "Requires the listed external calls in order, including their targets and arguments.",
    },
    Clause {
        name: "traps_if",
        scope: "The call must fail whenever this condition holds",
        help: "A call satisfying this condition must not succeed. The condition does not select an error code.",
    },
    Clause {
        name: "validates",
        scope: "Must perform the specified signature checks",
        help: "Requires the listed signature checks with these arguments.",
    },
    Clause {
        name: "authorizes",
        scope: "Must authorize the specified nested calls",
        help: "Requires these nested authorization requests.",
    },
    Clause {
        name: "uses",
        scope: "May use only the listed host operations",
        help: "Allows the listed host operations. Include arguments to constrain them.",
    },
];

pub fn clause(name: &str) -> Option<&'static Clause> {
    CLAUSES.iter().find(|c| c.name == name)
}

pub fn is_clause(name: &str) -> bool {
    clause(name).is_some()
}

fn clauses(src: &Source, mut j: usize) -> (Vec<Range<usize>>, usize) {
    let mut rules = vec![];
    while is_clause(src.word(j)) && src.word(j + 1) == "{" {
        let end = src.pair(j + 1).map_or(src.tokens.len(), |p| p + 1);
        rules.push(j..end);
        j = end;
    }
    (rules, j)
}

pub struct Group {
    pub keyword: usize,
    pub open: usize,
    pub end: usize,
    pub rules: Vec<Range<usize>>,
}

pub fn groups(s: &Source) -> Vec<Group> {
    (0..s.tokens.len())
        .filter_map(|i| {
            if s.parent(i).is_some() || s.word(i) != "conditions" || !s.tokens.get(i + 1)?.name() {
                return None;
            }
            let open = if s.word(i + 2) == "(" {
                s.pair(i + 2)? + 1
            } else {
                i + 2
            };
            if s.word(open) != "{" {
                return None;
            }
            let end = s.pair(open).map_or(s.tokens.len(), |close| close + 1);
            let (rules, _) = clauses(s, open + 1);
            Some(Group {
                keyword: i,
                open,
                end,
                rules,
            })
        })
        .collect()
}

pub struct Function {
    pub keyword: usize,
    pub args: usize,
    pub signature_end: usize, // exclusive token index
    pub rules: Vec<Range<usize>>,
    pub body: Option<usize>,
    pub end: usize,
}

// Delimiter pairs do not include generic parameter lists. Account for
// nested bounds and for arrows in Fn bounds while recovering partial input.
pub fn after_generics(s: &Source, mut at: usize) -> Option<usize> {
    if s.word(at) != "<" {
        return Some(at);
    }
    let mut depth = 1;
    at += 1;
    while depth > 0 {
        match s.word(at) {
            "<" => depth += 1,
            ">" if s.word(at - 1) != "-" => depth -= 1,
            "" | ";" | "}" | "fn" => return None,
            _ => {}
        }
        at = s.pair(at).filter(|&p| p > at).unwrap_or(at) + 1;
    }
    Some(at)
}

impl Function {
    fn parse(src: &Source, i: usize) -> Option<Self> {
        let args = after_generics(src, i + 2)?;
        if !src.tokens.get(i + 1)?.name() || src.word(args) != "(" {
            return None;
        }
        let mut j = src.pair(args)? + 1;
        if src.word(j) == "-" && src.word(j + 1) == ">" {
            j += 2;
            while !matches!(src.word(j), "" | "{" | "}" | ";" | "fn" | "where")
                && !is_clause(src.word(j))
            {
                // A partial rule on the line after the signature should not
                // become part of the return type.
                if j > args + 3 && src.tokens[j].name() && src.tokens[j - 1].name() {
                    break;
                }
                j = src.pair(j).filter(|&p| p > j).unwrap_or(j) + 1;
            }
        }
        if src.word(j) == "where" {
            while !matches!(src.word(j), "" | "{" | "}" | ";" | "fn") && !is_clause(src.word(j)) {
                j += 1;
            }
        }
        let signature_end = j;
        let (rules, j) = clauses(src, j);
        let body = (src.word(j) == "{").then_some(j);
        let end = if let Some(open) = body {
            src.pair(open).map_or(src.tokens.len(), |p| p + 1)
        } else if src.word(j) == ";" {
            j + 1
        } else {
            j
        };
        Some(Self {
            keyword: i,
            args,
            signature_end,
            rules,
            body,
            end,
        })
    }

    fn spec_lines(&self, src: &Source) -> Option<(u32, u32)> {
        let start = src.position(src.end(self.signature_end - 1)).line;
        let last = self.rules.last()?;
        src.pair(last.start + 1)?;
        let mut end = src.position(src.end(last.end - 1)).line;
        if src.position(src.start(last.end)).line == end && last.end < src.tokens.len() {
            // Never fold the opening brace or an inline body.
            end = end.saturating_sub(1);
        }
        (end > start).then_some((start, end))
    }
}

pub fn functions(src: &Source) -> Vec<Function> {
    (0..src.tokens.len())
        .filter(|&i| src.word(i) == "fn")
        .filter_map(|i| Function::parse(src, i))
        .collect()
}

pub fn blocks(src: &Source, fns: &[Function], groups: &[Group]) -> Vec<(u32, u32)> {
    let mut spans: Vec<_> = fns.iter().filter_map(|f| f.spec_lines(src)).collect();
    for g in groups {
        if let Some(close) = src.pair(g.open) {
            let start = src.position(src.start(g.open)).line;
            let end = src.position(src.end(close)).line;
            if start < end {
                spans.push((start, end));
            }
        }
    }
    for kw in 0..src.tokens.len() {
        if src.word(kw) == "invariant" && src.word(kw + 1) == "{" {
            if let Some(close) = src.pair(kw + 1) {
                let start = src.position(src.start(kw)).line;
                let end = src.position(src.end(close)).line;
                if start < end {
                    spans.push((start, end));
                }
            }
        }
    }
    spans.sort_unstable();
    spans
}

pub fn folds(src: &Source, specs: &[(u32, u32)]) -> Vec<Value> {
    let mut folds: Vec<_> = specs.iter().map(|&(a, b)| (a, b, "region")).collect();
    let mut add = |a: usize, b: usize, kind: &'static str| {
        let start = src.position(a).line;
        let end = src.position(b).line;
        let n = specs.partition_point(|&(line, _)| line <= start);
        if end > start && (n == 0 || specs[n - 1].1 < start) {
            folds.push((start, end, kind));
        }
    };
    for (i, t) in src.tokens.iter().enumerate() {
        if src.word(i) == "{" {
            if let Some(close) = t.pair {
                add(t.span.start, src.end(close), "region");
            }
        }
    }
    let mut comments = src.comments.iter().peekable();
    while let Some(span) = comments.next() {
        let mut end = span.end;
        if src.text[span.clone()].starts_with("//") {
            while let Some(next) = comments.peek() {
                let gap = &src.text[end..next.start];
                if !gap.trim().is_empty()
                    || gap.matches('\n').count() != 1
                    || !src.text[(*next).clone()].starts_with("//")
                {
                    break;
                }
                end = next.end;
                comments.next();
            }
        }
        add(span.start, end, "comment");
    }
    folds.sort_unstable_by_key(|&(a, b, _)| (a, std::cmp::Reverse(b)));
    folds.dedup_by_key(|(a, _, _)| *a);
    folds
        .into_iter()
        .map(|(a, b, kind)| json!({"startLine":a,"endLine":b,"kind":kind}))
        .collect()
}
