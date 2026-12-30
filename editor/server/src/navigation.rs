use crate::{
    language,
    sdk_docs::markup,
    structure::clause,
    symbols::{Decl, Kind},
    Document,
};
use serde_json::{json, Value};

impl Document {
    pub fn record_at(&self, open: usize) -> Option<&str> {
        let s = &self.src;
        if open == 0
            || s.word(open) != "{"
            || (open >= 2 && matches!(s.word(open - 2), "struct" | "impl" | "match" | ">"))
        {
            return None;
        }
        let name = if s.word(open - 1) == "Self" {
            s.word(self.index.containing_impl(open)?.name)
        } else {
            s.word(open - 1)
        };
        if open >= 4 && s.word(open - 2) == ":" && s.word(open - 3) == ":" {
            let mut ty = s.word(open - 4);
            if ty == "Self" {
                ty = s.word(self.index.containing_impl(open)?.name);
            }
            if self.index.named(ty).any(|d| d.kind == Kind::Enum) {
                return Some(name);
            }
        }
        (self
            .index
            .named(name)
            .any(|d| matches!(d.kind, Kind::Event | Kind::Struct))
            || self.sdk_type(name).is_some_and(|e| !e.fields.is_empty()))
        .then_some(name)
    }

    fn field_owner(&self, i: usize) -> Option<&str> {
        let s = &self.src;
        if s.word(i + 1) == ":" && s.word(i + 2) != ":" {
            return self.record_at(s.parent(i)?);
        }
        None
    }

    pub fn resolve(&self, i: usize) -> Option<&Decl> {
        let s = &self.src;
        let idx = &self.index;
        if let Some(d) = idx.entries.get(&i).filter(|d| d.kind != Kind::Impl) {
            return Some(d);
        }
        if i >= 2
            && s.word(i - 2) == "apply"
            && s.word(i - 1) == "{"
            && self.rule_at(i) == Some("apply")
        {
            return idx.named(s.word(i)).find(|d| d.kind == Kind::Conditions);
        }
        if let Some(name) = self.field_owner(i) {
            return idx
                .named(name)
                .flat_map(|d| idx.children(d.name))
                .find(|d| d.kind == Kind::Field && s.word(d.name) == s.word(i));
        }
        if s.word(i) == "Self" {
            let owner = idx.containing_impl(i)?;
            return idx
                .named(s.word(owner.name))
                .find(|d| d.kind == Kind::Struct);
        }
        if (i >= 3 && s.word(i - 1) == ":" && s.word(i - 2) == ":")
            || (i >= 2 && s.word(i - 1) == "." && s.word(i - 2) != ".")
        {
            let r = self.receiver(i - 1)?;
            return self
                .members(&r)
                .into_iter()
                .find(|d| s.word(d.name) == s.word(i));
        }
        idx.named(s.word(i)).rev().find(|d| d.visible(i))
    }

    pub fn definition(
        &self,
        i: usize,
        uri: &str,
        locations: &serde_json::Map<String, Value>,
    ) -> Option<Value> {
        let s = &self.src;
        let name = s.word(i);
        if let Some(label) = self.reply(i) {
            return Some(self.location(label, uri));
        }
        let sdk = |key: &str| {
            locations
                .get(key)
                .filter(|location| {
                    location["uri"]
                        .as_str()
                        .is_some_and(|uri| uri.starts_with("rattle-sdk:/"))
                })
                .cloned()
        };
        if crate::imports::module(s, i)
            .is_some_and(|module| crate::imports::names(module).contains(&name))
        {
            return sdk(name);
        }
        if let Some(decl) = self.resolve(i) {
            return Some(self.location(decl.name, uri));
        }
        if let Some(owner) = self.field_owner(i) {
            return sdk(&format!("{owner}.{name}"));
        }
        if let Some(r) = i.checked_sub(1).and_then(|j| self.receiver(j)) {
            let base = crate::sdk::base(&r.ty);
            if let Some(client) = self.client(base) {
                if name == "new" {
                    return Some(self.location(client.name, uri));
                }
                let method = name.strip_prefix("try_")?;
                let decl = self
                    .index
                    .children(client.name)
                    .find(|d| s.word(d.name) == method)?;
                return Some(self.location(decl.name, uri));
            }
            if !r.instance && base == "token" {
                if crate::imports::names("token").contains(&name) {
                    return sdk(name);
                }
                if name == "Client" {
                    return sdk("TokenClient");
                }
                return sdk(&format!("TokenClient.{name}"))
                    .or_else(|| sdk(&format!("StellarAssetClient.{name}")));
            }
            if !r.instance && crate::imports::names(base).contains(&name) {
                return sdk(name);
            }
            if let Some(entry) = self.sdk_type(&r.ty) {
                if entry.members(r.instance).contains_key(name) {
                    return sdk(&format!("{base}.{name}"));
                }
            }
            let method = self
                .sdk_methods(&r.ty, r.instance)
                .find(|m| m.name == name)?;
            let owner = match method.name {
                "into_val" => "IntoVal",
                "to_xdr" => "ToXdr",
                "unwrap_optimized" => "UnwrapOptimized",
                _ => base,
            };
            return sdk(&format!("{owner}.{name}"));
        }
        if let Some(client) = self.client(name) {
            return Some(self.location(client.name, uri));
        }
        if s.parent(i)
            .is_some_and(|p| p > 0 && s.word(p - 1) == "derive")
        {
            return None;
        }
        sdk(name)
    }

    fn location(&self, i: usize, uri: &str) -> Value {
        json!({"uri":uri,"range":self.src.range(self.src.tokens[i].span.clone())})
    }

    pub fn references(&self, i: usize, uri: &str, include: bool) -> Vec<Value> {
        if let Some(label) = self.reply(i) {
            return (0..self.src.tokens.len())
                .filter(|&j| (include || j != label) && self.reply(j) == Some(label))
                .map(|j| self.location(j, uri))
                .collect();
        }
        let Some(decl) = self.resolve(i) else {
            return vec![];
        };
        (0..self.src.tokens.len())
            .filter(|&j| {
                (include || j != decl.name)
                    && self.src.word(j) == self.src.word(decl.name)
                    && self.resolve(j).is_some_and(|d| d.name == decl.name)
            })
            .map(|j| self.location(j, uri))
            .collect()
    }

    pub fn hover(&self, i: usize) -> Option<Value> {
        let s = &self.src;
        let contents = markup(self.hover_text(i).or_else(|| self.reference(i))?);
        Some(json!({"range":s.range(s.tokens[i].span.clone()), "contents":contents}))
    }

    fn hover_text(&self, i: usize) -> Option<String> {
        let s = &self.src;
        let name = s.word(i);
        if crate::imports::module(s, i)
            .is_some_and(|module| crate::imports::names(module).contains(&name))
        {
            if let Some(entry) = crate::sdk_docs::catalog().types.get(name) {
                return Some(entry.render(None, true));
            }
        }
        if let Some(help) = self.proof_help(i) {
            return Some(help);
        }
        if let Some(help) = self.condition_help(i) {
            return Some(help);
        }
        if name == "_" {
            return Some(language::describe(
                "_",
                "Infer a type from the surrounding expression, or ignore this part of a pattern.",
            ));
        }
        if let Some(entry) = self.field_owner(i).and_then(|ty| self.sdk_type(ty)) {
            return Some(entry.fields.get(name)?.help(entry, true));
        }
        if let Some(open) = s.parent(i) {
            let owner = language::attribute_owner(s, open);
            if let Some((_, label, docs)) = language::lookup(language::options(owner), name) {
                return Some(language::describe(label, docs));
            }
            if owner == "contractevent" && i == open + 1 && s.word(i + 1) == ")" {
                return Some(markdown(name, "Fixed event topic symbol."));
            }
        }
        if s.parent(i)
            .is_some_and(|p| p > 0 && s.word(p - 1) == "derive")
        {
            if let Some((_, label, docs)) = language::lookup(language::DERIVES, name) {
                return Some(language::describe(label, docs));
            }
        }
        if s.word(i + 1) == "[" {
            if let Some((_, label, docs)) = language::lookup(language::SPECIAL, name) {
                return Some(language::describe(label, docs));
            }
        }
        if s.word(i + 1) == "!" {
            if let Some((_, label, docs)) = language::lookup(language::MACROS, name) {
                return Some(language::describe(label, docs));
            }
        }
        let receiver = i.checked_sub(1).and_then(|j| self.receiver(j));
        if let Some(r) = &receiver {
            if let Some(call) = self.generated_call(r, name) {
                return Some(markdown(&format!("{}\n{}", r.ty, call.label()), &call.docs));
            }
        }
        if let Some(d) = self.resolve(i) {
            let ty = self.declared_type(d);
            let mut label = d.label.clone();
            if d.kind == Kind::Local && d.ty.is_empty() {
                if let Some(ty) = &ty {
                    label.push_str(&format!(": {ty}"));
                }
            }
            let mut text = markdown(&label, &d.doc(s));
            if matches!(
                d.kind,
                Kind::Param | Kind::Local | Kind::Field | Kind::Const | Kind::Static
            ) {
                if let Some(help) = ty.as_deref().and_then(|ty| self.type_help(ty, true)) {
                    text.push_str("\n\n---\n\n");
                    text.push_str(&help);
                }
            }
            return Some(text);
        }
        if let Some(rule) = clause(name) {
            return Some(markdown(&format!("{name} {{ … }}"), rule.help));
        }
        if name == "result" {
            if self.group_at(i).is_some() {
                return Some(markdown(
                    "result",
                    "The successful return value of the method applying this group.",
                ));
            }
            let d = self
                .index
                .entries
                .get(&(self.function_at(i)?.keyword + 1))?;
            return Some(markdown(
                &format!("result: {}", d.ty),
                "The successful return value of this method.",
            ));
        }
        if name == "response" {
            if let Some(ty) = self.response_type(i) {
                return Some(markdown(
                    &format!("response({}) -> {ty}", s.word(i + 2)),
                    "Result of the corresponding external call in the calls clause.",
                ));
            }
        }
        match self.rule_at(i) {
            Some("uses") => {
                if let Some(call) = crate::generated::host_calls().get(name) {
                    return Some(markdown(&call.label(), &call.docs));
                }
            }
            Some("emits") if self.analysis.numeric_events.contains(name) => {
                return Some(markdown(
                    &format!("{name}(result: u32)"),
                    "Event emitted by the numeric contract.",
                ));
            }
            _ => {}
        }
        if let Some(slot) = self.slot_at(i) {
            return Some(markdown(
                &slot.label(name),
                "Storage entry inferred from the contract by the Rattle compiler.",
            ));
        }
        if let Some(client) = self.client(name) {
            return Some(markdown(
                &format!("struct {name}"),
                &format!(
                    "Contract client generated for the {} trait.",
                    s.word(client.name)
                ),
            ));
        }
        if name == "old" {
            return Some(markdown(
                "old(expression)",
                "The value at entry to this method.",
            ));
        }
        if let Some(r) = receiver {
            if let Some(method) = self.sdk_methods(&r.ty, r.instance).find(|m| m.name == name) {
                return Some(self.method_help(&r.ty, method, true));
            }
            if let Some(entry) = self.sdk_type(&r.ty) {
                if let Some(field) = entry.members(r.instance).get(name) {
                    return Some(field.help(entry, true));
                }
            }
            if r.instance {
                if let Some(ty) = crate::infer::tuple_field(&r.ty, name) {
                    return Some(markdown(
                        &format!("{name}: {ty}"),
                        "Tuple field, numbered from zero.",
                    ));
                }
                return None;
            }
            if let Some(label) = language::constant(&r.ty, name) {
                return Some(language::describe(
                    &label,
                    "Associated constant of the integer type.",
                ));
            }
        }
        if i > 0 && s.word(i - 1) == "." && matches!(name, "data" | "expect") {
            return None;
        }
        let mut start = i;
        while start >= 3
            && s.word(start - 1) == ":"
            && s.word(start - 2) == ":"
            && s.tokens[start - 3].name()
        {
            start -= 3;
        }
        let path: String = (start..=i).map(|j| s.word(j)).collect();
        if let Some(description) = self.type_help(&path, true) {
            return Some(description);
        }
        if let Some((_, doc)) = crate::imports::MODULES.iter().find(|x| x.0 == name) {
            return Some(language::describe(&format!("mod {name}"), doc));
        }
        language::word(name).map(|&(_, label, docs)| language::describe(label, docs))
    }
}

/// Treat the user's source and doc comments as text, never as Markdown links.
pub fn markdown(signature: &str, docs: &str) -> String {
    let label = signature.replace('`', "ˋ");
    let mut text = format!("```rattle\n{label}\n```");
    if !docs.is_empty() {
        text.push_str("\n\n");
        for ch in docs.chars() {
            if "\\`[]()!<>*_#~|".contains(ch) {
                text.push('\\');
            }
            text.push(ch);
        }
    }
    text
}
