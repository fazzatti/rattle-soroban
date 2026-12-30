//! Keep explanations local to the synchronized document. No prover runs here.
//! Only complete clauses receive hints. In a checked file, describe a complex
//! rule's scope when it cannot be paraphrased accurately in one short line.
mod explain;
use crate::{
    navigation::markdown,
    source::Source,
    structure::{clause, Function, Group},
    symbols::{label, split_arguments, Kind},
    Document,
};
use std::{collections::BTreeMap, ops::Range};
use syn::{parse::Parser, punctuated::Punctuated, Expr, Token};

#[derive(serde::Serialize)]
pub struct Hint {
    /// Inclusive lines of the enclosing signature, independent of folding.
    header: (u32, u32),
    start: u32,
    end: u32,
    text: String,
    #[serde(skip)]
    pub inline: bool,
}

pub type Hints = BTreeMap<usize, Hint>;

pub fn hints(s: &Source, fns: &[Function], groups: &[Group], checked: bool) -> Hints {
    let mut hints = Hints::new();
    // The folding anchor is the last signature line. Use the actual parsed
    // signature so any parameter line also selects this declaration's rules.
    let owners = fns
        .iter()
        .map(|f| {
            let start = f.keyword.saturating_sub(1);
            let first = if s.word(start) == "pub" {
                start
            } else {
                f.keyword
            };
            (first, f.signature_end - 1, &f.rules)
        })
        .chain(groups.iter().map(|g| (g.keyword, g.open, &g.rules)));
    for (first, last, rules) in owners {
        let header = (
            s.position(s.start(first)).line,
            s.position(s.end(last)).line,
        );
        for range in rules {
            if s.pair(range.start + 1).is_none() {
                continue;
            }
            if let Some(text) = description(s, range, groups, checked) {
                hints.insert(
                    range.start,
                    Hint {
                        header,
                        start: s.position(s.start(range.start)).line,
                        end: s.position(s.end(range.end - 1)).line,
                        inline: range.end == s.tokens.len()
                            || s.position(s.start(range.end)).line
                                > s.position(s.end(range.end - 1)).line,
                        text,
                    },
                );
            }
        }
    }
    // Drop all proc-macro source buffers after extracting the display strings.
    proc_macro2::extra::invalidate_current_thread_spans();
    hints
}

fn description(
    s: &Source,
    range: &Range<usize>,
    groups: &[Group],
    checked: bool,
) -> Option<String> {
    let rule = clause(s.word(range.start))?;
    let text = if range.len() > 128 {
        // Preserve the analysis budget for large clauses. A checked rule can
        // still describe its scope without a second parse of its expression.
        None
    } else if rule.name == "apply" {
        applied(s, range, groups)
    } else {
        let raw = &s.text[s.end(range.start + 1)..s.start(range.end - 1)];
        let input = rattle_soroban::normalize_comparisons(raw);
        Punctuated::<Expr, Token![,]>::parse_terminated
            .parse_str(&input)
            .ok()
            .and_then(|args| {
                let entries = args.into_iter().collect::<Vec<_>>();
                let direct = explain::summary(rule.name, &entries);
                if checked {
                    direct.or_else(|| explain::detail(rule, &entries))
                } else {
                    direct
                }
            })
    };
    text.filter(|text| text.chars().count() <= 110 && !text.contains(['\r', '\n']))
        .or_else(|| checked.then(|| rule.scope.into()))
}

fn applied(s: &Source, range: &Range<usize>, groups: &[Group]) -> Option<String> {
    let name = range.start + 2;
    let g = groups
        .iter()
        .find(|g| s.word(g.keyword + 1) == s.word(name))?;
    let n = g.rules.len();
    if n == 0 || s.pair(g.open)? != g.rules.last()?.end {
        return None;
    }
    let args = if s.word(name + 1) == "(" && s.pair(name + 1)? == range.end - 2 {
        split_arguments(s, name + 2..range.end - 2)
    } else if name + 1 == range.end - 1 {
        vec![]
    } else {
        return None;
    };
    let params = if s.word(g.keyword + 2) == "(" {
        split_arguments(s, g.keyword + 3..g.open - 1)
    } else {
        vec![]
    };
    if params.len() != args.len() {
        return None;
    }
    let mut text = format!("Applies {n} condition{}", if n == 1 { "" } else { "s" });
    if !args.is_empty() {
        let bindings = params
            .iter()
            .zip(args)
            .map(|(p, arg)| format!("{} = {}", s.word(p.start), label(s, arg)))
            .collect::<Vec<_>>();
        text.push_str(&format!(" with {}", bindings.join(", ")));
    }
    Some(text)
}

impl Document {
    pub fn group_at(&self, i: usize) -> Option<&Group> {
        let n = self.groups.partition_point(|g| g.keyword <= i);
        self.groups.get(n.checked_sub(1)?).filter(|g| i < g.end)
    }

    pub fn condition_help(&self, i: usize) -> Option<String> {
        let s = &self.src;
        let name = s.word(i);
        let using = i >= 2 && s.word(i - 2) == "apply" && s.word(i - 1) == "{";
        let pos = if using { i - 2 } else { i };
        let summary = &self.hints.get(&pos)?.text;
        let line = s.position(s.start(pos)).line as usize + 1;
        if let Some(rules) = self.analysis.expansions.get(&line) {
            return Some(markdown(
                &rules.join("\n"),
                &format!(
                    "{summary}.\n\nExpanded obligations at this line. Run Verify to check them."
                ),
            ));
        }
        if s.word(pos) == "apply" {
            let d = self
                .index
                .named(s.word(pos + 2))
                .find(|d| d.kind == Kind::Conditions)?;
            let source = &s.text[s.start(d.span.start)..s.end(d.span.end - 1)];
            let doc = d.doc(s);
            let description = format!("{summary}.\n\n{doc}");
            return Some(markdown(source, description.trim_end()));
        }
        let detail = clause(name)?.help;
        Some(markdown(
            &format!("{name} {{ … }}"),
            &format!("{summary}.\n\n{detail}"),
        ))
    }
}
