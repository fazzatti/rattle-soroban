//! Parse the supported Rattle Rust dialect. Every accepted construct has a
//! lowering. In particular, never silently erase an unrecognized specification.
use crate::spec::{normalize, Clause, Kind};
use std::collections::{BTreeSet, HashMap, HashSet};
use syn::parse::{Parse, ParseStream};
use syn::{braced, bracketed, parenthesized, Ident, LitInt, LitStr, Result, Token};

pub struct Program(pub Vec<Function>);

pub struct Function {
    pub name: String,
    pub args: Vec<String>,
    pub clauses: Vec<Clause>,
    pub locals: u32,
    pub body: Vec<Op>,
    pub output: Output,
}

#[derive(Clone, Copy)]
pub enum Output {
    U32,
    String,
}

/// Typed stack operations. Each numeric expression leaves one untagged u32.
pub enum Op {
    Const(u32),
    Read(String, u32),
    Add,
    Load(u32),
    Bind(u32),
    Store(String),
    Literal(String),
}

pub fn parse(src: &str) -> Result<Program> {
    syn::parse_str(&normalize(src))
}

impl Program {
    /// Require a specification for every export when checking the module.
    /// Only interface, storage names and specifications cross this boundary.
    pub fn manifest(&self) -> std::result::Result<Vec<u8>, String> {
        let mut entries = vec![];
        for f in &self.0 {
            if !matches!(f.output, Output::U32) {
                return Err(format!(
                    "{}: verification supports u32 returns only",
                    f.name
                ));
            }
            if !f.clauses.iter().any(|c| c.kind == Kind::Ensures) {
                return Err(format!("{}: missing ensures clause", f.name));
            }
            let keys: Vec<_> = f
                .body
                .iter()
                .filter_map(|op| match op {
                    Op::Read(k, _) | Op::Store(k) => Some(k.clone()),
                    _ => None,
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            for key in &keys {
                if f.args.contains(key) || matches!(key.as_str(), "old" | "result") {
                    return Err(format!("{}: ambiguous storage name '{key}'", f.name));
                }
            }
            for clause in &f.clauses {
                clause
                    .check_names(&f.args, &keys)
                    .map_err(|e| format!("{}: {e}", f.name))?;
            }
            entries.push(serde_json::json!({
                "name": f.name, "args": f.args, "keys": keys, "clauses": f.clauses,
            }));
        }
        serde_json::to_vec(&entries).map_err(|err| err.to_string())
    }
}

pub(crate) fn word(input: ParseStream, expected: &str) -> Result<()> {
    let token: Ident = input.parse()?;
    if token != expected {
        return Err(syn::Error::new(
            token.span(),
            format!("expected {expected}"),
        ));
    }
    Ok(())
}

pub(crate) fn end(input: ParseStream) -> Result<()> {
    if input.is_empty() {
        Ok(())
    } else {
        Err(input.error("unexpected tokens"))
    }
}

impl Parse for Program {
    fn parse(input: ParseStream) -> Result<Self> {
        input.parse::<Token![#]>()?;
        input.parse::<Token![!]>()?;
        let dialect;
        bracketed!(dialect in input);
        word(&dialect, "dialect")?;
        let language;
        parenthesized!(language in dialect);
        word(&language, "Rust")?;
        end(&language)?;
        end(&dialect)?;

        let mut names = HashSet::new();
        let mut functions = Vec::new();
        while !input.is_empty() {
            let function: Function = input.parse()?;
            if !names.insert(function.name.clone()) {
                return Err(input.error(format!("duplicate export: {}", function.name)));
            }
            functions.push(function);
        }
        if functions.is_empty() {
            return Err(input.error("expected a contract function"));
        }
        Ok(Program(functions))
    }
}

impl Parse for Function {
    fn parse(input: ParseStream) -> Result<Self> {
        input.parse::<Token![#]>()?;
        let attr;
        bracketed!(attr in input);
        word(&attr, "contract")?;
        end(&attr)?;
        input.parse::<Token![pub]>()?;
        input.parse::<Token![fn]>()?;
        let id: Ident = input.parse()?;
        let name = id.to_string();
        if !is_symbol(&name, 32) || name.starts_with("__") || name == "memory" {
            return Err(syn::Error::new(
                id.span(),
                "invalid or reserved export name",
            ));
        }
        let params;
        parenthesized!(params in input);
        let mut args = vec![];
        let mut body = Body::default();
        while !params.is_empty() {
            let id: Ident = params.parse()?;
            let arg = id.to_string();
            if args.len() >= 32 {
                return Err(syn::Error::new(id.span(), "at most 32 arguments"));
            }
            if !is_symbol(&arg, 30) || matches!(arg.as_str(), "result" | "old") {
                return Err(syn::Error::new(
                    id.span(),
                    "invalid or reserved argument name",
                ));
            }
            if body.names.insert(arg.clone(), args.len() as u32).is_some() {
                return Err(syn::Error::new(id.span(), "duplicate argument"));
            }
            params.parse::<Token![:]>()?;
            word(&params, "u32")?;
            args.push(arg);
            if !params.is_empty() {
                params.parse::<Token![,]>()?;
            }
        }
        input.parse::<Token![->]>()?;
        let output = if input.peek(Token![&]) {
            input.parse::<Token![&]>()?;
            word(input, "str")?;
            Output::String
        } else {
            word(input, "u32")?;
            Output::U32
        };
        let mut clauses = vec![];
        while input.peek(Ident) {
            clauses.push(input.parse()?);
        }
        let block;
        braced!(block in input);
        match output {
            Output::String => {
                let literal: LitStr = block.parse()?;
                if literal.value().len() > 1024 {
                    return Err(syn::Error::new(literal.span(), "string exceeds 1024 bytes"));
                }
                body.ops.push(Op::Literal(literal.value()));
            }
            Output::U32 => body.statements(&block)?,
        }
        end(&block)?;
        Ok(Self {
            name,
            args,
            clauses,
            output,
            locals: body.names.len() as u32,
            body: body.ops,
        })
    }
}

fn is_symbol(name: &str, limit: usize) -> bool {
    !name.is_empty()
        && name.len() <= limit
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn key(input: ParseStream) -> Result<String> {
    let literal: LitStr = input.parse()?;
    if !is_symbol(&literal.value(), 9) {
        return Err(syn::Error::new(
            literal.span(),
            "expected 1-9 letters, digits or underscores",
        ));
    }
    Ok(literal.value())
}

pub(crate) fn number(input: ParseStream) -> Result<u32> {
    let literal: LitInt = input.parse()?;
    if !matches!(literal.suffix(), "" | "u32") {
        return Err(syn::Error::new(literal.span(), "expected u32"));
    }
    literal.base10_parse()
}

#[derive(Default)]
struct Body {
    names: HashMap<String, u32>,
    ops: Vec<Op>,
}

impl Body {
    fn statements(&mut self, input: ParseStream) -> Result<()> {
        loop {
            if input.peek(Token![let]) {
                input.parse::<Token![let]>()?;
                let name: Ident = input.parse()?;
                input.parse::<Token![=]>()?;
                self.expr(input)?;
                let index = self.names.len() as u32;
                if self.names.insert(name.to_string(), index).is_some() {
                    return Err(syn::Error::new(name.span(), "duplicate binding"));
                }
                self.ops.push(Op::Bind(index));
            } else if is_store(input) {
                word(input, "storage")?;
                input.parse::<Token![::]>()?;
                word(input, "set")?;
                let args;
                parenthesized!(args in input);
                let k = key(&args)?;
                args.parse::<Token![,]>()?;
                self.expr(&args)?;
                end(&args)?;
                self.ops.push(Op::Store(k));
            } else {
                return self.expr(input);
            }
            input.parse::<Token![;]>()?;
        }
    }

    fn expr(&mut self, input: ParseStream) -> Result<()> {
        self.term(input)?;
        while input.peek(Token![+]) {
            input.parse::<Token![+]>()?;
            self.term(input)?;
            self.ops.push(Op::Add);
        }
        Ok(())
    }

    fn term(&mut self, input: ParseStream) -> Result<()> {
        if input.peek(LitInt) {
            self.ops.push(Op::Const(number(input)?));
        } else if input.peek(syn::token::Paren) {
            let inner;
            parenthesized!(inner in input);
            self.expr(&inner)?;
            end(&inner)?;
        } else {
            let name: Ident = input.parse()?;
            if name == "storage" && input.peek(Token![::]) {
                input.parse::<Token![::]>()?;
                word(input, "get_or_default")?;
                let args;
                parenthesized!(args in input);
                let k = key(&args)?;
                args.parse::<Token![,]>()?;
                let default = number(&args)?;
                end(&args)?;
                self.ops.push(Op::Read(k, default));
            } else {
                let local = self.names.get(&name.to_string()).ok_or_else(|| {
                    syn::Error::new(name.span(), format!("unknown local: {name}"))
                })?;
                self.ops.push(Op::Load(*local));
            }
        }
        Ok(())
    }
}

fn is_store(input: ParseStream) -> bool {
    let look = input.fork();
    word(&look, "storage").is_ok()
        && look.parse::<Token![::]>().is_ok()
        && word(&look, "set").is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHECKED: &str = r#"#![dialect(Rust)]
#[contract]
pub fn update(amount: u32) -> u32
    requires { x + amount <= u32::MAX }
    traps_if { x + amount > u32::MAX }
    ensures { result ≡ old(x) + amount }
    ensures { x ≡ result }
{
    let next = storage::get_or_default("x", 0) + amount;
    storage::set("x", next);
    next
}"#;

    #[test]
    fn rejects_unsupported_constructs_instead_of_erasing_them() {
        let example = r#"#![dialect(Rust)]
            #[contract] pub fn read() -> u32 { 0 }
            #[contract] pub fn write() -> u32 {
                let next = 0 + 1;
                storage::set("x", next);
                next
            }"#;
        assert!(parse(example).is_ok());
        for altered in [
            example.replace("-> u32 {", "-> u32 assumes { result > 0 } {"),
            example.replace("pub fn read", "#[never_panics] pub fn read"),
            example.replace("pub fn read", "pub fn write"),
            example.replace("read()", "read(user: Address)"),
            example.replace("0 + 1", "unknown + 1"),
            example.replace("0 + 1", "0 + 4294967296"),
            example.replace("0 + 1", "0 + 1u64"),
            example.replace("\"x\"", "\"longsymbol\""),
            example.replace("next);", "next, 0);"),
        ] {
            assert!(parse(&altered).is_err(), "accepted: {altered}");
        }
    }

    #[test]
    fn accepts_new_exports_and_composed_expressions() {
        let src = r#"#![dialect(Rust)]
             #[contract]
             pub fn score() -> u32 {
                 let base = storage::get_or_default("round1", 11);
                 storage::set("round2", base + (2 + 3));
                 base + 5
             }"#;
        let program = parse(src).unwrap();
        assert_eq!(program.0[0].name, "score");
    }

    #[test]
    fn accepts_inline_operators_and_preserves_string_literals() {
        let src = CHECKED
            .replace("<=", "≤")
            .replace(" > ", " ≥ ")
            .replace("x ≡ result", "x ≠ (result + 1)");
        let program = parse(&src).unwrap();
        let spec: serde_json::Value = serde_json::from_slice(&program.manifest().unwrap()).unwrap();
        let clauses = &spec[0]["clauses"];
        assert_eq!(clauses[0]["op"], "<=");
        assert_eq!(clauses[1]["op"], ">=");
        assert_eq!(clauses[2]["op"], "==");
        assert_eq!(clauses[2]["line"], 6);
        assert_eq!(clauses[3]["op"], "!=");
        let literal = r##"#![dialect(Rust)] #[contract] pub fn glyphs() -> &str { r#"≡ ≠ ≥ ≤"# }"##;
        assert!(matches!(&parse(literal).unwrap().0[0].body[0],
            Op::Literal(value) if value == "≡ ≠ ≥ ≤"));
    }

    #[test]
    fn rejects_invalid_arguments_clauses_and_names() {
        let src = CHECKED;
        assert!(parse(src).unwrap().manifest().is_ok());
        for altered in [
            src.replace("amount: u32", "amount: u32, amount: u32"),
            src.replace("amount: u32", "old: u32"),
            src.replace("amount: u32", "result: u32"),
            src.replace("amount: u32", "amount: i64"),
            src.replace("amount: u32", "amount: u32, x: u32"),
            src.replace("amount: u32", "arg_name_longer_than_thirty_characters: u32"),
            src.replace(
                "amount: u32",
                &(0..33).map(|i| format!("arg{i}: u32,")).collect::<String>(),
            ),
            src.replace("old(x)", "old(x + 1)"),
            src.replace("old(x)", "old(amount)"),
            src.replace("old(x)", "old(typo)"),
            src.replace("x ≡ result", "next == result"),
            src.replace("x ≡ result", "x = result"),
            src.replace("x ≡ result", "x == result || true"),
            src.replace("x ≡ result", "x == result * 2"),
            src.replace("requires { x", "requires { old(x)"),
            src.replace("requires { x", "requires { result"),
        ] {
            assert!(
                parse(&altered).map_or(true, |p| p.manifest().is_err()),
                "accepted: {altered}"
            );
        }
    }
}
