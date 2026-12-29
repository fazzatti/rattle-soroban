//! The SDK guest is compiled for wasm32v1-none. Resolve only settings
//! available without invoking Cargo or build scripts on the source tree.
use super::BuildResult;
use std::collections::BTreeSet;
use syn::{
    parenthesized,
    parse::{Parse, ParseStream},
    Ident, LitBool, LitStr, Token,
};

#[derive(Default)]
pub(super) struct Context {
    // A bare Rust file has no Cargo feature selection.
    pub features: Option<BTreeSet<String>>,
    pub debug: Option<bool>,
}

impl Context {
    pub fn target(name: &str) -> BuildResult<bool> {
        let name = name.trim();
        if !name.starts_with("cfg") {
            return Ok(name == "wasm32v1-none");
        }
        let list = syn::parse_str::<syn::MetaList>(name)?;
        if !list.path.is_ident("cfg") || !matches!(list.delimiter, syn::MacroDelimiter::Paren(_)) {
            return Err(format!("Invalid target configuration {name}.").into());
        }
        // Cargo target tables are evaluated before package features and
        // per-profile settings are available.
        list.parse_args::<Predicate>()?.evaluate(&Self::default())
    }

    fn value(&self, key: &str, value: Option<&str>) -> BuildResult<bool> {
        // rustc 1.96.0 --print cfg --target wasm32v1-none, release mode.
        let active = match (key, value) {
            ("test" | "doc" | "doctest" | "proc_macro" | "windows" | "unix", None) => false,
            ("debug_assertions", None) => self
                .debug
                .ok_or("Cannot determine cfg(debug_assertions) for this build.")?,
            ("feature", Some(name)) => {
                let features = self.features.as_ref().ok_or(
                    "Feature predicates require a package manifest outside target tables.",
                )?;
                features.contains(name)
            }
            ("target_abi" | "target_env", Some(s)) => s.is_empty(),
            ("target_arch", Some(s)) => s == "wasm32",
            ("target_endian", Some(s)) => s == "little",
            ("target_family", Some(s)) => s == "wasm",
            ("target_feature", Some(s)) => s == "mutable-globals",
            ("target_has_atomic", Some(s)) => matches!(s, "8" | "16" | "32" | "64" | "ptr"),
            ("target_os", Some(s)) => s == "none",
            ("target_pointer_width", Some(s)) => s == "32",
            ("target_vendor", Some(s)) => s == "unknown",
            ("panic", Some(s)) => s == "abort",
            _ => {
                return Err(format!(
                    "Cannot determine cfg predicate {key}. Migration does not run build scripts."
                )
                .into())
            }
        };
        Ok(active)
    }
}

pub(super) enum Predicate {
    Literal(bool),
    Setting(String, Option<String>),
    All(bool, Vec<Self>),
    Not(Box<Self>),
}

impl Predicate {
    pub fn read(input: ParseStream, depth: u32) -> syn::Result<Self> {
        if depth >= 64 {
            return Err(input.error("cfg predicate nesting exceeds 64 levels"));
        }
        if input.peek(LitBool) {
            return Ok(Self::Literal(input.parse::<LitBool>()?.value));
        }
        let key = input.parse::<Ident>()?.to_string();
        if input.peek(syn::token::Paren) {
            let inner;
            parenthesized!(inner in input);
            let mut parts = vec![];
            while !inner.is_empty() {
                parts.push(Self::read(&inner, depth + 1)?);
                if !inner.is_empty() {
                    inner.parse::<Token![,]>()?;
                }
            }
            return match key.as_str() {
                "all" | "any" => Ok(Self::All(key == "all", parts)),
                "not" if parts.len() == 1 => Ok(Self::Not(Box::new(parts.pop().unwrap()))),
                _ => Err(input.error("Use cfg(all(...)), cfg(any(...)) or cfg(not(predicate)).")),
            };
        }
        let value = if input.peek(Token![=]) {
            input.parse::<Token![=]>()?;
            Some(input.parse::<LitStr>()?.value())
        } else {
            None
        };
        Ok(Self::Setting(key, value))
    }

    pub fn evaluate(&self, context: &Context) -> BuildResult<bool> {
        match self {
            Self::Literal(b) => Ok(*b),
            Self::Setting(key, value) => context.value(key, value.as_deref()),
            Self::Not(arg) => Ok(!arg.evaluate(context)?),
            Self::All(all, parts) => {
                // An unknown flag does not affect an all() known to be
                // false, or an any() known to be true, in either order.
                let mut result = Ok(*all);
                for part in parts {
                    match part.evaluate(context) {
                        Ok(b) if b != *all => return Ok(b),
                        Err(e) => result = Err(e),
                        _ => {}
                    }
                }
                result
            }
        }
    }
}

impl Parse for Predicate {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let predicate = Self::read(input, 0)?;
        input.parse::<Option<Token![,]>>()?;
        Ok(predicate)
    }
}
