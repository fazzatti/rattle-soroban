//! Destructuring and lexical scopes. Index the names first and resolve the
//! input types lazily, just as for an ordinary let binding.
use crate::{
    infer::generics,
    sdk,
    source::Source,
    symbols::{label, split_arguments, until, Decl, Index, Kind},
    Document,
};
use std::ops::Range;

#[derive(Debug, Clone)]
pub enum Projection {
    Element,
    Tuple(usize),
    Case {
        owner: Option<String>,
        name: String,
        field: usize,
    },
}

fn block(s: &Source, open: usize) -> Range<usize> {
    open + 1..s.pair(open).unwrap_or(s.tokens.len()) + 1
}

impl Index {
    pub fn conditional(&mut self, s: &Source, i: usize) {
        let eq = until(s, i + 1, &["=", ";", "}"]);
        if s.word(eq) != "=" {
            return;
        }
        let open = until(s, eq + 1, &["{", ";", "}"]);
        if s.word(open) == "{" && open > eq + 1 {
            let split = (eq + 1..open)
                .find(|&j| s.parent(j) == s.parent(i) && s.word(j) == "&" && s.word(j + 1) == "&")
                .unwrap_or(open);
            self.pattern(
                s,
                i + 1..eq,
                Some(split - 1),
                split + 1..block(s, open).end,
                vec![],
            );
        }
    }

    pub fn destructure(&mut self, s: &Source, i: usize) {
        let open = until(s, i + 1, &["(", "[", "=", ";", "}"]);
        let Some(close) = s.pair(open) else {
            return;
        };
        if close <= open || s.word(close + 1) != "=" {
            return;
        }
        let end = until(s, close + 2, &[";", "}"]);
        let initializer = (close + 2..end)
            .find(|&p| s.word(p) == "else" && s.parent(p) == s.parent(i))
            .unwrap_or(end);
        let limit = s
            .parent(i)
            .and_then(|p| s.pair(p))
            .unwrap_or(s.tokens.len());
        self.pattern(
            s,
            i + 1..close + 1,
            Some(initializer - 1),
            end + 1..limit + 1,
            vec![],
        );
    }

    pub fn for_loop(&mut self, s: &Source, i: usize) {
        let keyword = until(s, i + 1, &["in", "{", ";", "}"]);
        if s.word(keyword) != "in" {
            return;
        }
        let open = until(s, keyword + 1, &["{", ";", "}"]);
        if s.word(open) != "{" || open <= keyword + 1 {
            return;
        }
        let mut projections = vec![];
        if !(keyword + 1..open).any(|j| s.word(j) == "." && s.word(j + 1) == ".") {
            projections.push(Projection::Element);
        }
        self.pattern(
            s,
            i + 1..keyword,
            Some(open - 1),
            block(s, open),
            projections,
        );
    }

    pub fn closure(&mut self, s: &Source, i: usize) {
        let end = until(s, i + 1, &["|", ";", "}", ")"]);
        if s.word(end) != "|" {
            return;
        }
        let stop = if s.word(end + 1) == "-" && s.word(end + 2) == ">" {
            let open = until(s, end + 3, &["{", ")", ";", "}"]);
            s.pair(open).unwrap_or(open)
        } else {
            until(s, end + 1, &[",", ")", ";", "}"])
        };
        for part in split_arguments(s, i + 1..end) {
            let name = part.start;
            if s.word(name + 1) == ":" && s.tokens[name].name() {
                let mut d = Decl::new(s, Kind::Local, name, part.clone());
                d.ty = label(s, name + 2..part.end);
                d.label = label(s, part);
                d.scope = end + 1..stop + 1;
                self.entries.insert(name, d);
            } else {
                self.pattern(s, part, None, end + 1..stop + 1, vec![]);
            }
        }
    }

    pub fn match_arms(&mut self, s: &Source, i: usize) {
        let open = until(s, i + 1, &["{", ";", "}"]);
        if s.word(open) != "{" || open <= i + 1 {
            return;
        }
        let end = s.pair(open).unwrap_or(s.tokens.len());
        let mut start = open + 1;
        while start < end {
            let arrow = (start..end)
                .find(|&j| {
                    s.parent(j) == Some(open)
                        && (s.word(j) == "," || s.word(j) == "=" && s.word(j + 1) == ">")
                })
                .unwrap_or(end);
            if arrow >= end || s.word(arrow) != "=" || s.word(arrow + 1) != ">" {
                break;
            }
            let body = arrow + 2;
            let stop = if s.word(body) == "{" {
                s.pair(body).map_or(end, |close| close + 1)
            } else {
                until(s, body, &[",", "}"]).min(end)
            };
            let guard = (start..arrow)
                .find(|&j| s.parent(j) == Some(open) && s.word(j) == "if")
                .unwrap_or(arrow);
            let mut first = start;
            for last in (start..guard)
                .filter(|&j| s.parent(j) == Some(open) && s.word(j) == "|")
                .chain([guard])
            {
                self.pattern(s, first..last, Some(open - 1), guard + 1..stop, vec![]);
                first = last + 1;
            }
            start = stop + usize::from(s.word(stop) == ",");
        }
    }

    fn pattern(
        &mut self,
        s: &Source,
        mut span: Range<usize>,
        init: Option<usize>,
        scope: Range<usize>,
        path: Vec<Projection>,
    ) {
        while span.start < span.end && matches!(s.word(span.start), "mut" | "ref" | "&") {
            span.start += 1;
        }
        if span.is_empty() {
            return;
        }
        let name = span.start;
        if s.word(name + 1) == "@" {
            span.end = name + 1;
        }
        if span.len() == 1 {
            if !s.tokens[name].name() || matches!(s.word(name), "_" | "None" | "true" | "false") {
                return;
            }
            let mut d = Decl::new(s, Kind::Local, name, span);
            d.scope = scope;
            d.initializer = init;
            if init.is_none() {
                d.label = format!("pattern binding {}", s.word(name));
            }
            d.projections = path;
            self.entries.insert(name, d);
            return;
        }
        let Some(open) = s
            .pair(span.end - 1)
            .filter(|&p| p >= name && matches!(s.word(p), "(" | "[" | "{"))
        else {
            return;
        };
        for (field, part) in split_arguments(s, open + 1..span.end - 1)
            .into_iter()
            .enumerate()
        {
            if s.word(open) == "{" {
                let binding = if s.word(part.start + 1) == ":" {
                    part.start + 2..part.end
                } else {
                    part
                };
                self.pattern(s, binding, None, scope.clone(), vec![]);
                continue;
            }
            let mut nested = path.clone();
            nested.push(if s.word(open) == "[" {
                Projection::Element
            } else if open == name {
                Projection::Tuple(field)
            } else {
                let owner = (open >= name + 4).then(|| s.word(open - 4).into());
                Projection::Case {
                    owner,
                    name: s.word(open - 1).to_string(),
                    field,
                }
            });
            self.pattern(s, part, init, scope.clone(), nested);
        }
    }
}

impl Document {
    pub fn project(&self, ty: &str, part: &Projection) -> Option<String> {
        let args = generics(ty);
        let head = sdk::base(ty);
        match part {
            Projection::Element => Some(match head {
                "Vec" => args.first()?.to_string(),
                "Map" => format!("({}, {})", args.first()?, args.get(1)?),
                "VecTryIter" => format!("Result<{}, ConversionError>", args.first()?),
                "MapTryIter" => format!(
                    "Result<({}, {}), ConversionError>",
                    args.first()?,
                    args.get(1)?
                ),
                "UnwrappedIter" => args.get(1)?.to_string(),
                "Bytes" | "BytesN" | "BytesIter" => "u8".into(),
                _ => return None,
            }),
            Projection::Tuple(i) => {
                crate::infer::tuple_field(ty, &i.to_string()).map(str::to_owned)
            }
            Projection::Case { owner, name, field } => {
                let base = owner.as_deref().unwrap_or(head);
                if matches!(
                    (base, name.as_str()),
                    ("Option", "Some") | ("Result", "Ok" | "Err")
                ) {
                    return args.get(usize::from(name == "Err")).map(|s| s.to_string());
                }
                let payload = if let Some(entry) = self.sdk_type(base) {
                    entry.variants.get(name)?.payload()?
                } else {
                    let parent = self.index.named(base).find(|d| d.kind == Kind::Enum)?;
                    let variant = self
                        .index
                        .children(parent.name)
                        .find(|v| self.src.word(v.name) == name)?;
                    variant.label.split_once('(')?.1.strip_suffix(')')?
                };
                sdk::arguments(payload).get(*field).map(|ty| ty.to_string())
            }
        }
    }
}
