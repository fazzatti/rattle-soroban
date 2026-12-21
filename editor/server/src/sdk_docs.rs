//! The checked-in catalog is generated from the parity SDK's rustdoc. Only
//! content from this catalog may include Markdown and outbound links.
use crate::{sdk, symbols::Kind, Document};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::OnceLock};

#[derive(Deserialize)]
pub struct Catalog {
    version: String,
    pub types: BTreeMap<String, TypeDoc>,
}

#[derive(Deserialize)]
pub struct TypeDoc {
    pub path: String,
    page: Option<String>,
    pub declaration: String,
    docs: String,
    source: Option<String>,
    pub methods: BTreeMap<String, MethodDoc>,
    #[serde(default)]
    pub fields: BTreeMap<String, MemberDoc>,
    #[serde(default)]
    pub variants: BTreeMap<String, MemberDoc>,
}

#[derive(Deserialize)]
pub struct MemberDoc {
    pub label: String,
    docs: String,
}

impl MemberDoc {
    pub fn field_type(&self) -> &str {
        self.label.split_once(": ").unwrap().1
    }

    pub fn payload(&self) -> Option<&str> {
        self.label
            .split_once('(')
            .and_then(|(_, args)| args.strip_suffix(')'))
    }

    pub fn help(&self, entry: &TypeDoc, hover: bool) -> String {
        let mut parts = vec![format!("`{}`", entry.path)];
        if hover {
            parts.push(format!("```rust\n{}\n```", self.label));
        }
        parts.push(if self.docs.is_empty() {
            entry.docs.clone()
        } else {
            self.docs.clone()
        });
        let anchor = if entry.variants.is_empty() {
            "structfield"
        } else {
            "variant"
        };
        let name = self.label.split([':', '(']).next().unwrap();
        let version = &catalog().version;
        parts.push(format!("[Rust SDK {version}](https://docs.rs/soroban-sdk/{version}/soroban_sdk/{}#{anchor}.{name})",entry.page.as_ref().unwrap()));
        parts.join("\n\n")
    }
}

impl TypeDoc {
    pub fn members(&self, instance: bool) -> &BTreeMap<String, MemberDoc> {
        if instance {
            &self.fields
        } else {
            &self.variants
        }
    }
}

#[derive(Deserialize)]
pub struct MethodDoc {
    pub signature: String,
    bounds: Option<String>,
    docs: String,
    source: Option<String>,
}

pub fn catalog() -> &'static Catalog {
    static REFERENCE: OnceLock<Catalog> = OnceLock::new();
    REFERENCE.get_or_init(|| {
        serde_json::from_str(include_str!("sdk.json")).expect("checked SDK catalog")
    })
}

pub fn markup(text: String) -> Value {
    json!({"kind": "markdown", "value": text})
}

impl Document {
    /// Prefer contract declarations over an identically named SDK type.
    pub fn sdk_type(&self, ty: &str) -> Option<&'static TypeDoc> {
        let name = sdk::base(ty);
        let entry = catalog().types.get(name)?;
        let head = sdk::head(ty);
        let path = head.strip_prefix("soroban_sdk::").unwrap_or(head);
        if path.contains("::") {
            return (path == "token::Client"
                || entry.path.strip_prefix("soroban_sdk::") == Some(path)
                || entry.path.strip_prefix("soroban_sdk::crypto::") == Some(path))
            .then_some(entry);
        }
        let shadowed = !head.starts_with("soroban_sdk::")
            && self.index.named(name).any(|d| {
                matches!(
                    d.kind,
                    Kind::Struct | Kind::Enum | Kind::Event | Kind::Type | Kind::Trait
                )
            });
        (!shadowed).then_some(entry)
    }

    pub fn sdk_methods(
        &self,
        ty: &str,
        instance: bool,
    ) -> impl Iterator<Item = &'static sdk::Method> {
        let name = sdk::base(ty);
        let sdk = self.sdk_type(ty);
        let known = catalog().types.contains_key(name);
        let local = self
            .index
            .named(name)
            .any(|d| matches!(d.kind, Kind::Struct | Kind::Enum));
        let value = sdk::primitive(name)
            || matches!(name, "Option" | "Result" | "bool" | "Error")
            || name.starts_with('(')
            || local && !known
            || sdk.is_some()
                && sdk::TYPES.contains(&name)
                && name != "Env"
                && !name.ends_with("Client")
                && !name.ends_with("Args");
        let enabled = !known || sdk.is_some();
        let nested = name != "Vec"
            || crate::infer::generics(ty)
                .first()
                .is_none_or(|ty| sdk::base(ty) == "Vec");
        sdk::methods(ty, instance, value || sdk.is_some(), value)
            .filter(move |m| enabled && (nested || m.name != "concat"))
    }
}

impl TypeDoc {
    /// The completion and signature widgets already show the declaration.
    /// Hover needs the full declaration, including the Rust where clause.
    pub fn render(&self, method: Option<&str>, hover: bool) -> String {
        let mut parts = vec![format!("`{}`", self.path)];
        let member = method.map(|name| &self.methods[name]);
        let bounds = member.and_then(|m| m.bounds.as_deref());
        let mut code = vec![];
        if hover {
            code.push(member.map_or(&self.declaration, |m| &m.signature).as_str());
        }
        code.extend(bounds);
        if !code.is_empty() {
            parts.push(format!("```rust\n{}\n```", code.join("\n")));
        }
        let docs = member.map_or(&self.docs, |m| &m.docs);
        if !docs.is_empty() {
            parts.push(docs.clone());
        }
        match (sdk::base(&self.path), method) {
            ("Env", Some("storage")) => parts.push(
                "Choose `instance()`, `persistent()` or `temporary()` for the entry’s lifetime."
                    .into(),
            ),
            (
                "Instance" | "Temporary" | "Persistent",
                Some("set" | "remove" | "update" | "try_update"),
            ) => parts
                .push("**Rattle** — Include this key in the method’s `modifies` clause.".into()),
            _ => {}
        }
        let version = &catalog().version;
        let mut links = vec![];
        if let Some(page) = &self.page {
            let anchor = method
                .map(|name| format!("#method.{name}"))
                .unwrap_or_default();
            links.push(format!("[Rust SDK {version}](https://docs.rs/soroban-sdk/{version}/soroban_sdk/{page}{anchor})"));
        }
        if let Some(source) = member.map_or(&self.source, |m| &m.source) {
            links.push(format!("[Source](https://github.com/stellar/rs-soroban-sdk/blob/v{version}/soroban-sdk/src/{source})"));
        }
        if !links.is_empty() {
            parts.push(links.join(" · "));
        }
        parts.join("\n\n")
    }
}

impl Document {
    pub fn method_help(&self, ty: &str, method: &sdk::Method, hover: bool) -> String {
        if let Some(note) = method.note {
            if hover {
                return crate::language::describe(&sdk::specialize(method.label, ty, &[]), note);
            }
            return note.into();
        }
        self.sdk_type(ty)
            .expect("method belongs to the SDK catalog")
            .render(Some(method.name), hover)
    }
}

impl Document {
    pub fn type_help(&self, ty: &str, hover: bool) -> Option<String> {
        if let Some(entry) = self.sdk_type(ty) {
            return Some(entry.render(None, hover));
        }
        crate::language::type_help(ty)
    }
}
