use crate::{
    infer::{is_storage, Receiver},
    language, sdk,
    sdk_docs::markup,
    source::Source,
    structure::CLAUSES,
    symbols::{Decl, Kind},
    Document,
};
use lsp_types::{CompletionItemKind as Item, InsertTextFormat};
use serde_json::{json, Value};
use std::collections::BTreeMap;

struct Suggestions<'a> {
    document: &'a Document,
    prefix: &'a str,
    next: &'a str,
    items: BTreeMap<String, Value>,
}

impl Suggestions<'_> {
    fn add(&mut self, name: &str, kind: Item, detail: &str) -> Option<&mut Value> {
        if !name.starts_with(self.prefix) || self.items.len() >= 512 {
            return None;
        }
        // Scope walks bindings from inner to outer. Once a name is taken,
        // never overwrite its type or docs with those of a shadowed symbol.
        let std::collections::btree_map::Entry::Vacant(entry) = self.items.entry(name.to_owned())
        else {
            return None;
        };
        Some(entry.insert(json!({"label":name,"kind":kind,"detail":detail})))
    }

    fn snippet(
        &mut self,
        name: &str,
        kind: Item,
        detail: &str,
        insert: &str,
        help: &str,
    ) -> Option<&mut Value> {
        let item = self.add(name, kind, detail)?;
        if !insert.is_empty() {
            item["insertText"] = json!(insert);
            item["insertTextFormat"] = json!(InsertTextFormat::SNIPPET);
        }
        if !help.is_empty() {
            item["documentation"] = json!(help);
        }
        Some(item)
    }

    fn callable(
        &mut self,
        name: &str,
        kind: Item,
        detail: &str,
        has_params: bool,
        help: &str,
    ) -> Option<&mut Value> {
        let text = if self.next == "(" {
            String::new()
        } else if has_params {
            format!("{name}($0)")
        } else {
            format!("{name}()")
        };
        self.snippet(name, kind, detail, &text, help)
    }

    fn symbol(&mut self, d: &Decl) {
        let doc = self.document;
        let name = doc.src.word(d.name);
        if !name.starts_with(self.prefix) {
            return;
        }
        let kind = match d.kind {
            Kind::Struct | Kind::Impl => Item::STRUCT,
            Kind::Event => Item::EVENT,
            Kind::Enum => Item::ENUM,
            Kind::Variant => Item::ENUM_MEMBER,
            Kind::Field => Item::FIELD,
            Kind::Const | Kind::Conditions => Item::CONSTANT,
            Kind::Type => Item::TYPE_PARAMETER,
            Kind::Trait => Item::INTERFACE,
            Kind::Static | Kind::Param | Kind::Local => Item::VARIABLE,
            Kind::Method | Kind::Function => {
                let kind = if d.kind == Kind::Method {
                    Item::METHOD
                } else {
                    Item::FUNCTION
                };
                self.callable(
                    name,
                    kind,
                    &d.label,
                    doc.index.children(d.name).next().is_some(),
                    &d.doc(&doc.src),
                );
                return;
            }
        };
        let ty = doc.declared_type(d);
        let detail = if d.kind == Kind::Local && d.ty.is_empty() {
            ty.as_ref().map(|ty| format!("{}: {ty}", d.label))
        } else {
            None
        };
        if let Some(item) = self.add(name, kind, detail.as_deref().unwrap_or(&d.label)) {
            if let Some(help) = ty.as_deref().and_then(|ty| doc.type_help(ty, false)) {
                item["documentation"] = markup(help);
            }
            if matches!(d.kind, Kind::Param | Kind::Local) {
                item["sortText"] = json!(format!("0{name}"));
            }
        }
    }

    fn member(&mut self, r: Receiver) {
        let doc = self.document;
        let base = sdk::base(&r.ty);
        if !r.instance && base == "host" {
            self.host_calls(true);
            return;
        }
        for call in doc.generated(&r) {
            let kind = if call.name == "new" {
                Item::CONSTRUCTOR
            } else {
                Item::METHOD
            };
            if let Some(item) = self.callable(
                &call.name,
                kind,
                &call.label(),
                !call.params.is_empty(),
                &call.docs,
            ) {
                item["labelDetails"] = json!({"detail":format!("({})",call.params.join(", ")), "description":call.output});
            }
        }
        if !r.instance
            && matches!(
                base,
                "soroban_sdk" | "token" | "auth" | "crypto" | "bls12_381" | "bn254" | "unwrap"
            )
        {
            self.imports(base);
        }
        for m in doc.sdk_methods(&r.ty, r.instance) {
            let Some(item) = self.callable(m.name, Item::METHOD, m.label, !m.params.is_empty(), "")
            else {
                continue;
            };
            let result = m.output(&r.ty, &[]);
            item["labelDetails"] = json!({"detail":format!("({})", sdk::specialize(&m.params.join(", "),&r.ty,&[])), "description":result});
            item["documentation"] = markup(doc.method_help(&r.ty, m, false));
        }
        if r.instance {
            if let Some(fields) = sdk::unborrow(&r.ty)
                .strip_prefix('(')
                .and_then(|args| args.strip_suffix(')'))
            {
                for (index, ty) in sdk::arguments(fields).iter().enumerate() {
                    if let Some(item) =
                        self.add(&index.to_string(), Item::FIELD, &format!("{index}: {ty}"))
                    {
                        if let Some(docs) = doc.type_help(ty, false) {
                            item["documentation"] = markup(docs);
                        }
                    }
                }
            }
        }
        if let Some(entry) = doc.sdk_type(&r.ty) {
            for (name, member) in entry.members(r.instance) {
                let item = if member.payload().is_some() {
                    self.callable(name, Item::ENUM_MEMBER, &member.label, true, "")
                } else {
                    let kind = if r.instance {
                        Item::FIELD
                    } else {
                        Item::ENUM_MEMBER
                    };
                    self.add(name, kind, &member.label)
                };
                if let Some(item) = item {
                    item["documentation"] = markup(member.help(entry, false));
                }
            }
        }
        for d in doc.members(&r) {
            self.symbol(d);
        }
        if !r.instance && (sdk::primitive(base) || matches!(base, "U256" | "I256")) {
            for name in ["BITS", "MAX", "MIN"] {
                self.add(
                    name,
                    Item::CONSTANT,
                    &language::constant(base, name).unwrap(),
                );
            }
        }
    }

    fn host_calls(&mut self, invoke: bool) {
        for (name, call) in crate::generated::host_calls() {
            if invoke {
                if let Some(item) = self.callable(
                    name,
                    Item::FUNCTION,
                    &call.label(),
                    !call.params.is_empty(),
                    &call.docs,
                ) {
                    item["labelDetails"] = json!({"detail":format!("({})",call.params.join(", ")), "description":call.output});
                }
            } else {
                self.snippet(name, Item::REFERENCE, &call.label(), "", &call.docs);
            }
        }
    }

    fn rules(&mut self, group: bool) {
        for rule in CLAUSES {
            let name = rule.name;
            if group && name == "apply" {
                continue;
            }
            let insert = if self.next == "{" {
                String::new()
            } else {
                format!("{name} {{ $0 }}")
            };
            self.snippet(
                name,
                Item::KEYWORD,
                "Verification clause",
                &insert,
                rule.help,
            );
        }
    }

    fn events(&mut self) {
        let doc = self.document;
        for name in &doc.analysis.numeric_events {
            self.callable(
                name,
                Item::EVENT,
                &format!("{name}(result: u32)"),
                true,
                "Event emitted by the numeric contract.",
            );
        }
        for d in doc.index.entries.values().filter(|d| d.kind == Kind::Event) {
            let fields = doc
                .index
                .children(d.name)
                .map(|p| p.label.as_str())
                .collect::<Vec<_>>();
            let name = doc.src.word(d.name);
            self.callable(
                name,
                Item::EVENT,
                &format!("{name}({})", fields.join(", ")),
                !fields.is_empty(),
                "Fields follow declaration order.",
            );
        }
    }

    fn types(&mut self) {
        let doc = self.document;
        for d in doc.index.entries.values() {
            if matches!(d.kind, Kind::Struct | Kind::Enum | Kind::Type | Kind::Event) {
                self.symbol(d);
            }
            if let Some(client) = &d.client {
                self.add(client, Item::CLASS, "Contract client");
            }
        }
        for &name in sdk::TYPES {
            if let Some(entry) = doc.sdk_type(name) {
                if let Some(item) = self.add(name, Item::STRUCT, &entry.declaration) {
                    item["documentation"] = markup(entry.render(None, false));
                }
            } else if let Some(item) = self.add(name, Item::STRUCT, name) {
                if let Some(text) = language::type_help(name) {
                    item["documentation"] = markup(text);
                }
            }
        }
    }

    fn scope(&mut self, i: usize, rule: Option<&str>, keys: bool) {
        let doc = self.document;
        for d in doc.index.entries.values().rev().filter(|d| d.visible(i)) {
            if keys
                && !(matches!(
                    d.kind,
                    Kind::Const | Kind::Param | Kind::Enum | Kind::Struct
                ) && d.ty != "Env")
            {
                continue;
            }
            if rule == Some("requires_auth")
                && !matches!(sdk::base(&d.ty), "Address" | "MuxedAddress")
            {
                continue;
            }
            self.symbol(d);
        }
        if keys {
            return;
        }
        if let Some(rule) = rule {
            if rule != "requires_auth" {
                for (name, info) in &doc.analysis.storage {
                    if info.domain != "executable_refs" && !name.contains('[') {
                        let label = crate::generated::Slot::from(info).label(name);
                        self.snippet(
                            name,
                            Item::VARIABLE,
                            &label,
                            "",
                            "Storage entry inferred by the Rattle compiler.",
                        );
                    }
                }
            }
            for storage in ["instance", "persistent", "temporary", "executable_refs"] {
                let insert = if self.next == "[" {
                    String::new()
                } else {
                    format!("{storage}[$0]")
                };
                self.snippet(
                    storage,
                    Item::KEYWORD,
                    "Storage entry",
                    &insert,
                    "A storage lookup in a rule yields an optional value.",
                );
            }
            if rule == "ensures" {
                self.add("result", Item::VARIABLE, "Returned value");
                self.callable(
                    "live_until",
                    Item::FUNCTION,
                    "live_until(Table[key]) -> u32",
                    true,
                    "Observe a live entry's inclusive last ledger.",
                );
                self.callable(
                    "old",
                    Item::FUNCTION,
                    "old(expression)",
                    true,
                    "Evaluate in the pre-state.",
                );
                self.callable(
                    "response",
                    Item::FUNCTION,
                    "response(index)",
                    true,
                    "Use a call label or a zero-based index. The call must execute on this path.",
                );
            }
            if matches!(rule, "reads" | "modifies" | "requires_auth") {
                return;
            }
        } else {
            self.help_items(language::KEYWORDS, Item::KEYWORD);
            if doc.index.containing_impl(i).is_some() {
                self.add("Self", Item::CLASS, "Enclosing contract");
            }
            for &(name, label, description) in language::MACROS {
                let suffix = match self.next {
                    "!" => "",
                    "(" | "[" => "!",
                    _ if label.contains("![") => "![$0]",
                    _ => "!($0)",
                };
                if let Some(item) = self.snippet(
                    &format!("{name}!"),
                    Item::FUNCTION,
                    label,
                    &format!("{name}{suffix}"),
                    "",
                ) {
                    item["documentation"] = markup(description.into());
                }
            }
        }
        self.help_items(language::VALUES, Item::VALUE);
        self.types();
    }

    fn help_items(&mut self, entries: &[language::Help], kind: Item) {
        for &(name, signature, docs) in entries {
            if let Some(item) = self.add(name, kind, signature) {
                item["documentation"] = markup(docs.into());
            }
        }
    }

    fn imports(&mut self, module: &str) {
        let doc = self.document;
        for &name in crate::imports::names(module) {
            if let Some(entry) = crate::sdk_docs::catalog().types.get(name) {
                if let Some(item) = self.add(name, Item::STRUCT, &entry.declaration) {
                    item["documentation"] = markup(entry.render(None, false));
                }
            } else if let Some((_, description)) =
                crate::imports::MODULES.iter().find(|x| x.0 == name)
            {
                self.snippet(name, Item::MODULE, "Soroban SDK module", "", description);
            } else if let Some(&(_, signature, note)) = language::word(name) {
                self.snippet(name, Item::REFERENCE, signature, "", note);
            } else if let Some(item) = self.add(name, Item::STRUCT, name) {
                item["documentation"] =
                    markup(doc.type_help(name, false).expect("checked SDK import"));
            }
        }
    }

    fn populate(&mut self, i: usize, at: usize) {
        let doc = self.document;
        let s = &doc.src;
        let prev = |distance| i.checked_sub(distance).map_or("", |j| s.word(j));
        if prev(1) == "(" && prev(2) == "response" {
            for label in doc.labels(i).filter(|j| *j < i) {
                self.add(
                    s.word(label),
                    Item::VARIABLE,
                    doc.reply_type(label).unwrap_or("Named external reply"),
                );
            }
            return;
        }
        if prev(1) == ":" && prev(2) == ":" {
            for &(family, id, args, help) in crate::proofs::LIBRARY {
                if family == prev(3) {
                    self.callable(
                        id,
                        Item::FUNCTION,
                        &format!("{family}::{id}({args})"),
                        true,
                        help,
                    );
                }
            }
            if !self.items.is_empty() {
                return;
            }
        }
        if let Some(module) = crate::imports::module(s, i) {
            self.imports(module);
            return;
        }
        if enclosing(s, at).is_some_and(|j| j > 0 && s.word(j) == "(" && s.word(j - 1) == "derive")
        {
            self.help_items(language::DERIVES, Item::INTERFACE);
            return;
        }
        if (prev(1) == "." && prev(2) != ".") || (prev(1) == ":" && prev(2) == ":") {
            if let Some(r) = doc.receiver(i - 1) {
                self.member(r);
            }
            return;
        }
        if prev(1) == ":" || (prev(1) == ">" && prev(2) == "-") {
            self.types();
            return;
        }
        if prev(1) == "[" && prev(2) == "#" {
            self.help_items(language::ATTRIBUTES, Item::KEYWORD);
            return;
        }
        if prev(1) == "[" && prev(2) == "!" && prev(3) == "#" {
            for &(name, label, docs) in language::INNER {
                let insert = if name == "dialect" {
                    "dialect(Rust)"
                } else {
                    name
                };
                self.snippet(insert, Item::KEYWORD, label, "", docs);
            }
            return;
        }
        if prev(1) == "[" && is_storage(prev(2)) {
            self.scope(i, None, true);
            return;
        }
        let mut parent = enclosing(s, at);
        if let Some(p) = parent.filter(|_| matches!(prev(1), "{" | "(" | ",")) {
            let options = language::options(language::attribute_owner(s, p));
            if !options.is_empty() {
                self.help_items(options, Item::PROPERTY);
                return;
            }
            if let Some(name) = doc.record_at(p) {
                if let Some(entry) = doc.sdk_type(name) {
                    for (name, field) in &entry.fields {
                        if let Some(item) = self.add(name, Item::FIELD, &field.label) {
                            item["documentation"] = markup(field.help(entry, false));
                        }
                    }
                }
                for decl in doc.index.named(name) {
                    for d in doc
                        .index
                        .children(decl.name)
                        .filter(|d| d.kind == Kind::Field)
                    {
                        self.symbol(d);
                    }
                }
                return;
            }
        }
        let mut rule = None;
        while let Some(p) = parent {
            if s.word(p) == "{" && p > 0 && crate::structure::is_clause(s.word(p - 1)) {
                rule = Some(s.word(p - 1));
                if rule == Some("apply") {
                    if enclosing(s, at) == Some(p) {
                        for g in &doc.groups {
                            let d = &doc.index.entries[&(g.keyword + 1)];
                            let name = s.word(d.name);
                            if doc.index.children(d.name).next().is_some() {
                                self.callable(name, Item::FUNCTION, &d.label, true, &d.doc(s));
                            } else {
                                self.snippet(name, Item::CONSTANT, &d.label, "", &d.doc(s));
                            }
                        }
                    } else {
                        for d in doc.index.entries.values().filter(|d| {
                            d.visible(i)
                                && matches!(d.kind, Kind::Param | Kind::Const)
                                && d.ty != "Env"
                        }) {
                            self.symbol(d);
                        }
                    }
                    return;
                }
                if rule == Some("uses")
                    && (prev(1) == "{" || (prev(1) == "," && s.parent(i - 1) == Some(p)))
                {
                    self.host_calls(false);
                }
                if rule == Some("emits")
                    && (prev(1) == "{" || (prev(1) == "," && s.parent(i - 1) == Some(p)))
                {
                    self.events();
                    return;
                }
                break;
            }
            parent = s.parent(p);
        }
        if rule.is_none() && doc.group_at(i).is_some_and(|g| i > g.open) {
            self.rules(true);
            return;
        }
        if rule.is_none()
            && doc.functions.iter().any(|f| {
                i >= f.signature_end
                    && i <= f.body.unwrap_or(f.end)
                    && (i == f.signature_end || f.rules.iter().any(|range| i == range.end))
            })
        {
            self.rules(false);
            return;
        }
        self.scope(i, rule, false);
    }
}

/// The open delimiter on the left of the insertion point, including an
/// unmatched opening delimiter in a still-incomplete expression.
pub fn enclosing(s: &Source, byte: usize) -> Option<usize> {
    let i = s.before(byte)?;
    if matches!(s.word(i), "(" | "[" | "{") {
        Some(i)
    } else {
        s.parent(i)
    }
}

impl Document {
    pub fn complete(&self, byte: usize) -> Vec<Value> {
        let s = &self.src;
        if s.in_trivia(byte) {
            return vec![];
        }
        let mut i = s.tokens.partition_point(|t| t.span.start < byte);
        let mut prefix = "";
        if i > 0 && s.tokens[i - 1].name() && s.end(i - 1) >= byte {
            i -= 1;
            prefix = &s.text[s.start(i)..byte];
        }
        // A brace on the next line starts the implementation. Never reuse
        // it as the opening delimiter for a new verification clause.
        let following = i + usize::from(!prefix.is_empty());
        let next = if s.position(s.start(following)).line == s.position(byte).line {
            s.word(following)
        } else {
            ""
        };
        let mut suggestions = Suggestions {
            document: self,
            prefix,
            next,
            items: BTreeMap::new(),
        };
        suggestions.populate(i, byte);
        suggestions.items.into_values().collect()
    }
}
