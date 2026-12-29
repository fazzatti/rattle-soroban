//! A file-local symbol index. Scopes use token positions (exclusive end).
//! Avoid text searches so comments and string literals cannot declare symbols.
use crate::{
    source::Source,
    structure::{after_generics, Function, Group},
};
use lsp_types::SymbolKind;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Struct,
    Event,
    Enum,
    Variant,
    Field,
    Trait,
    Impl,
    Function,
    Conditions,
    Method,
    Type,
    Const,
    Static,
    Param,
    Local,
}

impl Kind {
    fn symbol(self) -> SymbolKind {
        use Kind::*;
        match self {
            Struct => SymbolKind::STRUCT,
            Event => SymbolKind::EVENT,
            Enum => SymbolKind::ENUM,
            Variant => SymbolKind::ENUM_MEMBER,
            Field => SymbolKind::FIELD,
            Trait => SymbolKind::INTERFACE,
            Impl => SymbolKind::CLASS,
            Function => SymbolKind::FUNCTION,
            Conditions => SymbolKind::CONSTANT,
            Method => SymbolKind::METHOD,
            Type => SymbolKind::TYPE_PARAMETER,
            Const => SymbolKind::CONSTANT,
            Static | Param | Local => SymbolKind::VARIABLE,
        }
    }
}

#[derive(Debug)]
pub struct Decl {
    pub name: usize,
    pub span: Range<usize>,
    pub kind: Kind,
    pub owner: Option<usize>, // name token of parent declaration
    pub ty: String,
    pub label: String,
    pub scope: Range<usize>,
    pub initializer: Option<usize>,
    pub projections: Vec<crate::patterns::Projection>,
    pub client: Option<String>,
}

impl Decl {
    pub fn new(src: &Source, kind: Kind, name: usize, span: Range<usize>) -> Self {
        Self {
            name,
            kind,
            span,
            owner: None,
            ty: String::new(),
            label: src.word(name).to_owned(),
            scope: 0..src.tokens.len() + 1,
            initializer: None,
            projections: vec![],
            client: None,
        }
    }

    pub fn visible(&self, i: usize) -> bool {
        self.scope.contains(&i)
            && !matches!(
                self.kind,
                Kind::Field | Kind::Variant | Kind::Impl | Kind::Method | Kind::Conditions
            )
    }

    pub fn doc(&self, s: &Source) -> String {
        let start = header_start(s, self.span.start);
        let mut lines = vec![];
        for line in s.text[..s.start(start)].trim_end().rsplit('\n') {
            let Some(doc) = line.trim().strip_prefix("///") else {
                break;
            };
            lines.push(doc.trim());
            if lines.len() == 32 {
                break;
            }
        }
        lines.reverse();
        lines.join("\n")
    }
}

#[derive(Default)]
pub struct Index {
    pub sources: crate::reference::Names,
    pub entries: BTreeMap<usize, Decl>,
    names: HashMap<String, Vec<usize>>,
    children: HashMap<usize, Vec<usize>>,
}

impl Index {
    pub fn new(s: &Source, functions: &[Function], groups: &[Group]) -> Self {
        let mut index = Index {
            sources: crate::reference::Names::new(s),
            ..Index::default()
        };
        for g in groups {
            let name = g.keyword + 1;
            let mut d = Decl::new(s, Kind::Conditions, name, g.keyword..g.end);
            d.label = label(s, g.keyword..g.open);
            index.entries.insert(name, d);
            if g.open > name + 1 {
                index.members(s, name + 1, g.open - 1, name, Kind::Param);
            }
        }
        let mut owners = HashMap::new();
        let mut functions = functions.iter().peekable();
        for i in 0..s.tokens.len() {
            let owner = s.parent(i).and_then(|p| owners.get(&p).copied());
            match s.word(i) {
                "struct" | "enum" | "trait" | "impl" => {
                    let Some(name) = container_name(s, i) else {
                        continue;
                    };
                    let d = index.container(s, i, name, &mut owners);
                    let params = if d.kind == Kind::Impl {
                        i + 1
                    } else {
                        name + 1
                    };
                    index.generics(s, params, d.span.end);
                    index.entries.insert(d.name, d);
                }
                "fn" if functions.peek().is_some_and(|f| f.keyword == i) => {
                    let f = functions.next().unwrap();
                    index.method(s, f, owner);
                }
                "let" if i > 0 && matches!(s.word(i - 1), "if" | "while" | "&") => {
                    index.conditional(s, i)
                }
                "let" if matches!(s.word(i + 1), "(" | "[") || s.word(i + 2) == "(" => {
                    index.destructure(s, i)
                }
                "match" => index.match_arms(s, i),
                "|" if i > 0 && matches!(s.word(i - 1), "(" | "," | "move" | "=") => {
                    index.closure(s, i)
                }
                "const" if index.entries.contains_key(&(i + 1)) => {}
                "let" | "const" | "static" | "type" => index.binding(s, i),
                "for" => index.for_loop(s, i),
                _ => {}
            }
        }
        for (&id, d) in &index.entries {
            index
                .names
                .entry(s.word(id).to_owned())
                .or_default()
                .push(id);
            if let Some(p) = d.owner {
                index.children.entry(p).or_default().push(id);
            }
        }
        index
    }

    fn generics(&mut self, s: &Source, start: usize, end: usize) {
        if s.word(start) != "<" {
            return;
        }
        let Some(close) = after_generics(s, start) else {
            return;
        };
        for part in split_arguments(s, start + 1..close - 1) {
            let constant = s.word(part.start) == "const";
            let name = part.start + usize::from(constant);
            if name < part.end && is_name(s, name) {
                let mut d = Decl::new(s, Kind::Local, name, part.clone());
                d.label = format!("{}{}", if constant { "" } else { "type " }, label(s, part));
                d.scope = start + 1..end;
                self.entries.insert(name, d);
            }
        }
    }

    fn container(
        &mut self,
        s: &Source,
        i: usize,
        name: usize,
        owners: &mut HashMap<usize, usize>,
    ) -> Decl {
        let start = header_start(s, i);
        let attr = (start..i)
            .filter(|&j| s.word(j) == "[")
            .map(|j| s.word(j + 1));
        let kind = match s.word(i) {
            "struct" if attr.clone().any(|n| n == "contractevent") => Kind::Event,
            "struct" => Kind::Struct,
            "enum" => Kind::Enum,
            "trait" => Kind::Trait,
            _ => Kind::Impl,
        };
        let open = until(s, name + 1, &["{", ";", "}", "fn"]);
        let block = s.word(open) == "{";
        let end = if block {
            limit(s, open).min(s.tokens.len())
        } else {
            open
        };
        let mut d = Decl::new(
            s,
            kind,
            name,
            i..(end + usize::from(block)).min(s.tokens.len()),
        );
        d.label = label(s, i..open);
        if kind == Kind::Trait && attr.clone().any(|n| n == "contractclient") {
            d.client = Some(
                (start..i)
                    .find(|&j| {
                        s.word(j) == "name"
                            && s.word(j + 1) == "="
                            && s.parent(j).is_some_and(|p| {
                                crate::language::attribute_owner(s, p) == "contractclient"
                            })
                    })
                    .map_or_else(
                        || s.word(name).to_owned(),
                        |j| s.word(j + 2).trim_matches('"').to_owned(),
                    ),
            );
        }
        if block {
            owners.insert(open, name);
            let child = match kind {
                Kind::Enum => Some(Kind::Variant),
                Kind::Struct | Kind::Event => Some(Kind::Field),
                _ => None,
            };
            if child == Some(Kind::Field)
                && s.parent(i)
                    .is_some_and(|p| p >= 2 && s.word(p - 2) == "sol" && s.word(p - 1) == "!")
            {
                // Solidity ABI fields put the type before the name.
                let mut field = open + 1;
                while field + 1 < end {
                    let semi = until(s, field, &[";", "}"]).min(end);
                    if semi > field + 1 && is_name(s, semi - 1) {
                        let mut d = Decl::new(s, Kind::Field, semi - 1, field..semi);
                        d.owner = Some(name);
                        d.label = label(s, field..semi);
                        d.ty = label(s, field..semi - 1);
                        self.entries.insert(d.name, d);
                    }
                    field = semi + 1;
                }
            } else if let Some(child) = child {
                self.members(s, open, end, name, child);
            }
        }
        d
    }

    fn method(&mut self, s: &Source, f: &Function, owner: Option<usize>) {
        let name = f.keyword + 1;
        let kind = if owner.is_some() {
            Kind::Method
        } else {
            Kind::Function
        };
        let mut d = Decl::new(s, kind, name, f.keyword..f.end);
        d.owner = owner;
        d.label = label(s, f.keyword..f.signature_end);
        let close = s.pair(f.args).unwrap();
        d.ty = if s.word(close + 1) == "-" && close + 3 < f.signature_end {
            let end = (close + 3..f.signature_end)
                .find(|&j| s.word(j) == "where")
                .unwrap_or(f.signature_end);
            label(s, close + 3..end)
        } else {
            "()".into()
        };
        self.generics(s, name + 1, f.end);
        self.entries.insert(name, d);
        self.members(s, f.args, close, name, Kind::Param);
    }

    fn members(&mut self, s: &Source, open: usize, end: usize, owner: usize, kind: Kind) {
        for part in split_arguments(s, open + 1..end) {
            let mut name = part.start;
            while name < part.end && s.word(name) == "#" && s.word(name + 1) == "[" {
                name = s.pair(name + 1).unwrap_or(part.end) + 1;
            }
            while matches!(s.word(name), "pub" | "mut" | "ref" | "&") {
                name += 1;
            }
            if name >= part.end || !is_name(s, name) {
                continue;
            }
            let mut d = Decl::new(s, kind, name, name..part.end);
            d.label = label(s, name..part.end);
            d.owner = Some(owner);
            if kind == Kind::Param {
                let end = self.entries[&owner].span.end;
                let terminated =
                    matches!(s.word(end - 1), ";" | "}") && s.parent(end - 1) == s.parent(owner);
                d.scope = open + 1..end + usize::from(!terminated);
            }
            if s.word(name + 1) == ":" {
                d.ty = label(s, name + 2..part.end);
            } else if s.word(name) == "self" && kind == Kind::Param {
                if let Some(parent) = self.entries[&owner].owner {
                    d.ty = s.word(parent).into();
                }
            }
            if kind == Kind::Variant {
                d.ty = s.word(owner).into();
                if s.word(name + 1) == "{" {
                    self.members(s, name + 1, part.end - 1, name, Kind::Field);
                }
            }
            self.entries.insert(name, d);
        }
    }

    fn binding(&mut self, s: &Source, i: usize) {
        let kind = match s.word(i) {
            "let" => Kind::Local,
            "const" => Kind::Const,
            "static" => Kind::Static,
            _ => Kind::Type,
        };
        let name = i + 1 + usize::from(s.word(i + 1) == "mut");
        if !is_name(s, name) || s.word(name) == "_" {
            return;
        }
        let eq = until(s, name + 1, &["=", ";", "}", "let", "fn"]);
        let end = if s.word(eq) == "=" {
            until(s, eq + 1, &[";", "}", "let", "fn"])
        } else {
            eq
        };
        let mut d = Decl::new(s, kind, name, i..end);
        if kind == Kind::Local {
            let close = s.parent(i).map_or(s.tokens.len() + 1, |p| limit(s, p));
            // The insertion point just before the closing brace is
            // still inside this block.
            d.scope = end + 1..close + 1;
        }
        if s.word(name + 1) == ":" {
            d.ty = label(s, name + 2..eq);
        }
        if s.word(eq) == "=" && end > eq + 1 {
            d.initializer = Some(end - 1);
            if kind == Kind::Type {
                d.ty = label(s, eq + 1..end);
            }
        }
        d.label = label(s, i..if kind == Kind::Local { eq } else { end });
        if kind == Kind::Type {
            self.generics(s, name + 1, end);
        }
        self.entries.insert(name, d);
    }

    pub fn named<'a>(&'a self, word: &str) -> impl DoubleEndedIterator<Item = &'a Decl> {
        self.names
            .get(word)
            .into_iter()
            .flatten()
            .map(|i| &self.entries[i])
    }

    pub fn children(&self, parent: usize) -> impl Iterator<Item = &Decl> {
        self.children
            .get(&parent)
            .into_iter()
            .flatten()
            .map(|i| &self.entries[i])
    }

    pub fn containing_impl(&self, i: usize) -> Option<&Decl> {
        self.entries
            .range(..=i)
            .rev()
            .map(|(_, d)| d)
            .find(|d| d.kind == Kind::Impl && d.span.contains(&i))
    }

    pub fn outline(&self, s: &Source) -> Vec<Value> {
        self.entries
            .values()
            .filter(|d| d.owner.is_none() && d.kind != Kind::Local)
            .map(|d| self.symbol(s, d))
            .collect()
    }

    fn symbol(&self, s: &Source, d: &Decl) -> Value {
        let mut name = s.word(d.name).to_owned();
        if d.kind == Kind::Impl {
            name = format!("impl {name}");
        }
        let children: Vec<_> = self
            .children(d.name)
            .filter(|c| c.kind != Kind::Param)
            .map(|c| self.symbol(s, c))
            .collect();
        json!({"name":name,"kind":d.kind.symbol(),"detail":d.ty,
            "range":s.range(s.start(d.span.start)..s.end(d.span.end-1)),
            "selectionRange":s.range(s.tokens[d.name].span.clone()),"children":children})
    }
}

// In impl<T> Trait for Record<T>, Self and method lookups use Record.
fn container_name(s: &Source, i: usize) -> Option<usize> {
    let mut name = i + 1;
    if s.word(i) == "impl" {
        name = after_generics(s, name)?;
        let keyword = until(s, name, &["for", "{", "}", ";", "fn"]);
        if s.word(keyword) == "for" {
            name = keyword + 1;
        }
    }
    is_name(s, name).then_some(name)
}

fn is_name(s: &Source, i: usize) -> bool {
    s.tokens.get(i).is_some_and(|t| t.name())
}

pub fn header_start(s: &Source, i: usize) -> usize {
    let mut start = i;
    if start > 0 && s.word(start - 1) == "pub" {
        start -= 1;
    }
    while start > 0 && s.word(start - 1) == "]" {
        let Some(attr) = s.pair(start - 1) else {
            break;
        };
        if attr == 0 || s.word(attr - 1) != "#" {
            break;
        }
        start = attr - 1;
    }
    start
}

fn limit(s: &Source, i: usize) -> usize {
    s.pair(i).unwrap_or(s.tokens.len() + 1)
}

pub fn label(s: &Source, span: Range<usize>) -> String {
    if span.is_empty() {
        return String::new();
    }
    s.text[s.start(span.start)..s.end(span.end - 1)]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Skip nested expressions; never jump backwards at a closing delimiter.
pub fn until(s: &Source, mut i: usize, stops: &[&str]) -> usize {
    while i < s.tokens.len() && !stops.contains(&s.word(i)) {
        i = s.pair(i).filter(|&p| p > i).unwrap_or(i) + 1;
    }
    i
}

pub fn split_arguments(s: &Source, span: Range<usize>) -> Vec<Range<usize>> {
    let mut ranges = vec![];
    let mut start = span.start;
    let mut i = start;
    let mut angles: usize = 0;
    while i < span.end {
        match s.word(i) {
            "," if angles == 0 => {
                if start < i {
                    ranges.push(start..i);
                }
                start = i + 1;
            }
            "<" => angles += 1,
            ">" if i == 0 || s.word(i - 1) != "-" => angles = angles.saturating_sub(1),
            _ => {}
        }
        i = s.pair(i).filter(|&p| p > i).unwrap_or(i) + 1;
    }
    if start < span.end {
        ranges.push(start..span.end);
    }
    ranges
}
