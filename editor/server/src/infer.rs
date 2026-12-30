//! Conservative type queries for partially edited buffers. Only the compiler
//! decides whether a program is valid.
use crate::{
    sdk,
    source::Source,
    symbols::{label, split_arguments, Decl, Kind},
    Document,
};

pub struct Receiver {
    pub ty: String,
    pub instance: bool,
    pub at: usize,
}

impl Document {
    pub fn receiver(&self, sep: usize) -> Option<Receiver> {
        self.access(sep, 32)
    }

    fn access(&self, sep: usize, fuel: u8) -> Option<Receiver> {
        let s = &self.src;
        match s.word(sep) {
            "." if sep > 0 && s.word(sep - 1) != "." => Some(Receiver {
                ty: if self.slot_at(sep - 1).is_some() {
                    s.word(sep - 1).into()
                } else {
                    self.infer(sep - 1, fuel)?
                },
                instance: true,
                at: sep - 1,
            }),
            ":" if sep >= 3 && s.word(sep - 1) == ":" => {
                let (name, args) = callee(s, sep - 2)?;
                let head = match s.word(name) {
                    "Self" => s.word(self.index.containing_impl(name)?.name),
                    "Client" if name >= 3 && s.word(name - 3) == "token" => "TokenClient",
                    n => n,
                };
                let ty = if args.is_empty() {
                    self.expanded_type(head)
                } else {
                    format!("{}<{}>", head, args.join(", "))
                };
                Some(Receiver {
                    ty,
                    instance: false,
                    at: name,
                })
            }
            _ => None,
        }
    }

    pub fn declared_type(&self, d: &Decl) -> Option<String> {
        self.binding_type(d, 32)
    }

    fn binding_type(&self, d: &Decl, fuel: u8) -> Option<String> {
        if !d.ty.is_empty() {
            return Some(self.expanded_type(&d.ty));
        }
        let mut ty = self.infer(d.initializer?, fuel)?;
        for part in &d.projections {
            ty = self.project(&ty, part)?;
        }
        Some(self.expanded_type(&ty))
    }

    // Aliases are concrete in this dialect. Stop on recursive definitions
    // while the user is editing, even if a compiler diagnostic is present.
    pub fn expanded_type(&self, ty: &str) -> String {
        let mut value = ty;
        for _ in 0..48 {
            let Some(alias) = self
                .index
                .named(sdk::unborrow(value))
                .find(|d| d.kind == Kind::Type)
            else {
                break;
            };
            value = &alias.ty;
        }
        value.to_owned()
    }

    pub fn members<'a>(&'a self, r: &Receiver) -> Vec<&'a Decl> {
        let value = r
            .instance
            .then(|| self.slot_at(r.at))
            .flatten()
            .filter(|slot| self.in_rule(r.at) && slot.keys.is_empty());
        let name = sdk::base(value.as_ref().map_or(&r.ty, |slot| &slot.value));
        let mut result = vec![];
        for d in self.index.named(name) {
            match (r.instance, d.kind) {
                (false, Kind::Impl | Kind::Enum) | (true, Kind::Struct | Kind::Event) => {
                    result.extend(self.index.children(d.name));
                }
                (true, Kind::Impl | Kind::Trait) => {
                    result.extend(self.index.children(d.name).filter(|item| {
                        self.index
                            .children(item.name)
                            .any(|arg| self.src.word(arg.name) == "self")
                    }));
                }
                _ => {}
            }
        }
        if let Some(d) = self.client(name) {
            result.extend(self.index.children(d.name));
        }
        result
    }

    pub fn function_at(&self, i: usize) -> Option<&crate::structure::Function> {
        let n = self.functions.partition_point(|f| f.keyword <= i);
        self.functions.get(n.checked_sub(1)?).filter(|f| i < f.end)
    }

    fn infer(&self, i: usize, fuel: u8) -> Option<String> {
        let fuel = fuel.checked_sub(1)?;
        let s = &self.src;
        let word = s.word(i);
        match word {
            ")" | "]"
                if s.pair(i)
                    .is_some_and(|open| open >= 2 && s.word(open - 1) == "!") =>
            {
                let open = s.pair(i)?;
                let name = s.word(open - 2);
                let args = split_arguments(s, open + 1..i);
                // SDK macros take Env first. The shorthand omits it.
                let first = args.first().and_then(|a| {
                    s.tokens[a.end - 1]
                        .name()
                        .then(|| self.infer(a.end - 1, fuel))
                });
                let leading_env = first
                    .as_ref()
                    .and_then(|a| a.as_ref())
                    .is_some_and(|ty| sdk::base(ty) == "Env");
                let element = args.get(usize::from(leading_env));
                match name {
                    "bytes" => Some("Bytes".into()),
                    "bytesn" => Some("BytesN".into()),
                    "symbol" | "symbol_short" => Some("Symbol".into()),
                    "matches" => Some("bool".into()),
                    "vec" => Some(
                        element
                            .and_then(|a| {
                                if leading_env {
                                    self.infer(a.end - 1, fuel)
                                } else {
                                    first.unwrap_or_else(|| self.infer(a.end - 1, fuel))
                                }
                            })
                            .map_or("Vec".into(), |ty| format!("Vec<{ty}>")),
                    ),
                    "map" => {
                        let pair = element?;
                        let fields = split_arguments(s, pair.start + 1..pair.end.saturating_sub(1));
                        let k = self.infer(fields.first()?.end - 1, fuel / 2)?;
                        let v = self.infer(fields.get(1)?.end - 1, fuel / 2)?;
                        Some(format!("Map<{k}, {v}>"))
                    }
                    _ => None,
                }
            }
            ")" => {
                let open = s.pair(i)?;
                if open == 0
                    || (!s.tokens[open - 1].name() && s.word(open - 1) != ">")
                    || matches!(s.word(open - 1), "return" | "if" | "match")
                {
                    let parts = split_arguments(s, open + 1..i);
                    if parts.len() == 1 && s.word(i - 1) != "," {
                        return self.infer(i - 1, fuel);
                    }
                    // Share the query budget across siblings. Repeatedly
                    // pairing the same local must never cost exponential time.
                    let fuel = fuel / (parts.len().clamp(1, 255) as u8);
                    let mut ty = "(".to_owned();
                    for (n, part) in parts.iter().enumerate() {
                        if n > 0 {
                            ty.push_str(", ");
                        }
                        ty.push_str(&self.infer(part.end - 1, fuel).unwrap_or_else(|| "_".into()));
                        if ty.len() > 1024 {
                            return None;
                        }
                    }
                    ty.push(')');
                    return Some(ty);
                }
                let (name, explicit) = callee(s, open.checked_sub(1)?)?;
                let fun = s.word(name);
                if let Some(r) = name.checked_sub(1).and_then(|sep| self.access(sep, fuel)) {
                    if let Some(call) = self.generated_call(&r, fun) {
                        return Some(call.output);
                    }
                    if let Some(method) =
                        self.sdk_methods(&r.ty, r.instance).find(|m| m.name == fun)
                    {
                        if fun == "get"
                            && explicit.len() < 2
                            && matches!(sdk::base(&r.ty), "Instance" | "Persistent" | "Temporary")
                        {
                            if let Some(value) =
                                self.stored_value(open + 1..i, &r.ty.to_ascii_lowercase())
                            {
                                return Some(format!("Option<{value}>"));
                            }
                        }
                        return Some(method.output(&r.ty, &explicit));
                    }
                    if !r.instance
                        && self
                            .sdk_type(&r.ty)
                            .is_some_and(|entry| entry.variants.contains_key(fun))
                    {
                        return Some(r.ty);
                    }
                    return self
                        .members(&r)
                        .into_iter()
                        .find(|d| s.word(d.name) == fun)
                        .map(|d| d.ty.clone());
                }
                match fun {
                    "old" if i > open + 1 => self.infer(i - 1, fuel),
                    "response" => self.response_type(name).map(str::to_owned),
                    "Ok" if i > open + 1 => {
                        self.infer(i - 1, fuel).map(|ty| format!("Result<{ty}, E>"))
                    }
                    "Err" if i > open + 1 => {
                        self.infer(i - 1, fuel).map(|ty| format!("Result<T, {ty}>"))
                    }
                    "Some" if i > open + 1 => {
                        self.infer(i - 1, fuel).map(|ty| format!("Option<{ty}>"))
                    }
                    _ => self
                        .index
                        .named(fun)
                        .find(|d| matches!(d.kind, Kind::Function | Kind::Method))
                        .map(|d| d.ty.clone()),
                }
            }
            "}" => s
                .pair(i)
                .and_then(|p| p.checked_sub(1))
                .map(|id| s.word(id).into()),
            "]" => {
                let start = s.pair(i)?.checked_sub(1)?;
                if is_storage(s.word(start)) {
                    let value = self
                        .stored_value(start + 2..i, s.word(start))
                        .unwrap_or("T");
                    return Some(format!("Option<{value}>"));
                }
                if let Some(slot) = self.slot_at(start) {
                    return Some(slot.value);
                }
                let ty = self.infer(start, fuel)?;
                let args = generics(&ty);
                match sdk::base(&ty) {
                    "Vec" => args.first().map(|s| s.to_string()),
                    "Map" => args.get(1).map(|s| s.to_string()),
                    "Bytes" | "BytesN" => Some("u8".into()),
                    _ => None,
                }
            }
            "?" => self
                .infer(i.checked_sub(1)?, fuel)
                .and_then(|t| generics(&t).first().map(|t| t.to_string())),
            "result" => self
                .index
                .entries
                .get(&(self.function_at(i)?.keyword + 1))
                .map(|d| d.ty.clone()),
            "true" | "false" => Some("bool".into()),
            _ if i > 1 && s.word(i - 1) == "." && s.word(i - 2) != "." => {
                let r = self.access(i - 1, fuel)?;
                if let Some(field) = self
                    .sdk_type(&r.ty)
                    .and_then(|entry| entry.fields.get(word))
                {
                    return Some(field.field_type().into());
                }
                if let Some(field) = tuple_field(&r.ty, word) {
                    return Some(field.into());
                }
                self.members(&r)
                    .into_iter()
                    .find(|d| s.word(d.name) == word)
                    .map(|d| d.ty.clone())
            }
            _ if word.as_bytes().first().is_some_and(u8::is_ascii_digit) => {
                ["u32", "i32", "u64", "i64", "u128", "i128"]
                    .into_iter()
                    .find(|suffix| word.ends_with(suffix))
                    .map(str::to_string)
            }
            _ => {
                if let Some(slot) = self.storage_at(i) {
                    return Some(slot.value.clone());
                }
                let d = self.index.named(word).rev().find(|d| d.visible(i))?;
                self.binding_type(d, fuel)
            }
        }
    }
}

pub fn tuple_field<'a>(ty: &'a str, field: &str) -> Option<&'a str> {
    let fields = sdk::arguments(sdk::unborrow(ty).strip_prefix('(')?.strip_suffix(')')?);
    fields.get(field.parse::<usize>().ok()?).copied()
}

pub fn generics(ty: &str) -> Vec<&str> {
    ty.split_once('<')
        .and_then(|(_, rest)| rest.strip_suffix('>'))
        .map_or_else(Vec::new, sdk::arguments)
}

pub fn is_storage(s: &str) -> bool {
    matches!(
        s,
        "instance" | "persistent" | "temporary" | "executable_refs"
    )
}

/// Resolve the name and explicit arguments in e.g. get::<_, Address>.
pub fn callee(s: &Source, last: usize) -> Option<(usize, Vec<String>)> {
    if s.word(last) != ">" {
        return Some((last, vec![]));
    }
    let mut depth = 1;
    for j in (0..last).rev() {
        match s.word(j) {
            ">" => depth += 1,
            "<" => depth -= 1,
            ";" | "{" | "}" => break,
            _ => {}
        }
        if depth == 0 {
            if j < 3 || s.word(j - 1) != ":" || s.word(j - 2) != ":" {
                return None;
            }
            return Some((
                j - 3,
                split_arguments(s, j + 1..last)
                    .into_iter()
                    .map(|span| label(s, span))
                    .collect(),
            ));
        }
    }
    None
}

impl Document {
    pub fn in_rule(&self, i: usize) -> bool {
        self.rule_at(i).is_some()
    }
    pub fn rule_at(&self, i: usize) -> Option<&str> {
        // Whole-contract assertions belong to the module, outside any
        // function or reusable group. Include nested bindings and keys.
        let mut scope = self.src.parent(i);
        while let Some(open) = scope {
            if open > 0 && self.src.word(open) == "{" && self.src.word(open - 1) == "invariant" {
                return Some("invariant");
            }
            scope = self.src.parent(open);
        }
        self.function_at(i)
            .map(|f| &f.rules)
            .or_else(|| self.group_at(i).map(|g| &g.rules))?
            .iter()
            .find(|r| r.contains(&i))
            .map(|r| self.src.word(r.start))
    }

    pub fn storage_at(&self, i: usize) -> Option<&rattle_soroban::StorageInfo> {
        let name = self.src.word(i);
        let slot = self.analysis.storage.get(name)?;
        match self.index.named(name).rev().find(|d| d.visible(i)) {
            Some(d) if d.kind == Kind::Static => Some(slot),
            None if self.in_rule(i) => Some(slot),
            _ => None,
        }
    }

    fn stored_value(&self, span: std::ops::Range<usize>, domain: &str) -> Option<&str> {
        let s = &self.src;
        let name = span.into_iter().find(|&i| s.tokens[i].name())?;
        let wire = if s.word(name + 1) == ":" && s.word(name + 2) == ":" {
            s.word(name + 3)
        } else {
            let key = self
                .index
                .named(s.word(name))
                .rev()
                .find(|d| d.visible(name))?;
            if key.kind != Kind::Const {
                return None;
            }
            let end = key.initializer?;
            if end < 4 || !matches!(s.word(end - 4), "symbol_short" | "symbol") {
                return None;
            }
            s.word(end - 1).trim_matches('"')
        };
        self.analysis
            .storage
            .get(wire)
            .filter(|slot| slot.domain == domain)
            .map(|slot| slot.value.as_str())
    }

    pub fn response_type(&self, i: usize) -> Option<&str> {
        let fun = self.function_at(i)?;
        let name = self.src.word(fun.keyword + 1);
        if self.reply(i + 2).is_some() {
            return self.reply_type(i + 2);
        }
        let pos = self.src.word(i + 2).parse::<usize>().ok()?;
        self.analysis
            .responses
            .get(name)?
            .get(pos)
            .map(String::as_str)
    }
}
