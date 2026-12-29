//! Parse the supported Rattle Rust dialect. Every accepted construct has a
//! lowering. In particular, never silently erase an unrecognized specification.
use crate::manifest::{validate_contracts, Contract};
use crate::spec::{normalize, Clause, Effects, Kind};
use std::collections::{BTreeSet, HashMap, HashSet};
use syn::parse::{discouraged::Speculative, Parse, ParseStream};
use syn::{braced, bracketed, parenthesized, Ident, LitInt, LitStr, Result, Token};

pub struct Program(pub Vec<Function>);

pub struct Function {
    pub native: bool,
    pub name: String,
    pub args: Vec<String>,
    pub clauses: Vec<Clause>,
    pub effects: Effects,
    pub locals: u32,
    pub body: Vec<Op>,
    pub output: Output,
}

pub enum Output {
    U32,
    String(String),
    Constructor,
}

/// Typed stack operations. Each numeric expression leaves one untagged u32.
pub enum Op {
    Const(u32),
    Read(String, u32),
    Add,
    Load(u32),
    Bind(u32),
    Store(String),
    RequireAuth(String),
    Emit(String),
}

pub fn parse(src: &str) -> Result<Program> {
    syn::parse_str(&normalize(src))
}

pub(crate) fn parse_error(source: &str, err: syn::Error) -> String {
    use std::fmt::Write;
    let pos = err.span().start();
    let mut message = format!("Line {}, column {}   {err}", pos.line, pos.column + 1);
    if let Some(line) = source.lines().nth(pos.line.saturating_sub(1)) {
        let indent: String = line
            .chars()
            .take(pos.column)
            .map(|c| if c == '\t' { '\t' } else { ' ' })
            .collect();
        write!(message, "\n\n    {line}\n    {indent}^").unwrap();
    }
    message
}

impl Program {
    pub fn annotated(&self) -> bool {
        self.0.iter().any(|f| {
            !f.clauses.is_empty()
                || !f.effects.is_empty()
                || matches!(f.output, Output::Constructor)
                || f.body
                    .iter()
                    .any(|op| matches!(op, Op::RequireAuth(_) | Op::Emit(_)))
        })
    }

    /// Require a specification for each selected export.
    /// Only interface, storage names and specifications cross this boundary.
    pub fn manifest(&self, target: Option<&str>) -> std::result::Result<Vec<Contract>, String> {
        let mut entries = vec![];
        for f in &self.0 {
            if matches!(f.output, Output::String(_)) {
                return Err(format!(
                    "{}: verification supports u32 returns only",
                    f.name
                ));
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
            let entry = Contract {
                typed: None,
                optimization: Default::default(),
                name: f.name.clone(),
                args: f.args.clone(),
                keys,
                clauses: f.clauses.clone(),
                effects: f.effects.clone(),
            };
            entries.push(entry);
        }
        validate_contracts(&entries, target)?;
        Ok(entries)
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
        if functions.iter().any(|f| f.native != functions[0].native) {
            return Err(input.error("keep plain Rattle #[total] functions and Soroban #[contract] methods in separate files"));
        }
        Ok(Program(functions))
    }
}

impl Parse for Function {
    fn parse(input: ParseStream) -> Result<Self> {
        input.parse::<Token![#]>()?;
        let attr;
        bracketed!(attr in input);
        let attribute: Ident = attr.parse()?;
        let native = match attribute.to_string().as_str() {
            "contract" => false,
            "total" => true,
            _ => {
                return Err(syn::Error::new(
                    attribute.span(),
                    "expected #[contract] or #[total]",
                ))
            }
        };
        end(&attr)?;
        input.parse::<Token![pub]>()?;
        input.parse::<Token![fn]>()?;
        let id: Ident = input.parse()?;
        let name = id.to_string();
        if native && matches!(name.as_str(), "main" | "__constructor") {
            return Err(syn::Error::new(
                id.span(),
                "reserved function name for plain Rattle",
            ));
        }
        if name == "__constructor" {
            return Self::constructor(input);
        }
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
        let string = if input.peek(Token![&]) {
            input.parse::<Token![&]>()?;
            word(input, "str")?;
            true
        } else {
            word(input, "u32")?;
            false
        };
        let mut clauses = vec![];
        let mut effects = Effects::default();
        while input.peek(Ident) {
            if !effects.parse_next(input)? {
                clauses.push(input.parse()?);
            }
        }
        let block;
        braced!(block in input);
        let output = if string {
            let literal: LitStr = block.parse()?;
            if literal.value().len() > 1024 {
                return Err(syn::Error::new(literal.span(), "string exceeds 1024 bytes"));
            }
            Output::String(literal.value())
        } else {
            body.statements(&block)?;
            Output::U32
        };
        end(&block)?;
        if native
            && (string
                || !effects.is_empty()
                || clauses.iter().any(|c: &Clause| c.kind == Kind::TrapsIf)
                || body
                    .ops
                    .iter()
                    .any(|op| !matches!(op, Op::Const(_) | Op::Add | Op::Bind(_) | Op::Load(_))))
        {
            return Err(syn::Error::new(id.span(), "#[total] supports pure u32 functions only. Use #[contract] for Soroban extensions."));
        }
        Ok(Self {
            native,
            name,
            args,
            clauses,
            effects,
            output,
            locals: body.names.len() as u32,
            body: body.ops,
        })
    }
}

impl Function {
    /// The only address write is the one-time binding of a constructor argument
    /// to its namesake instance key. This is also checked on the optimized Wasm.
    fn constructor(input: ParseStream) -> Result<Self> {
        let params;
        parenthesized!(params in input);
        let owner: Ident = params.parse()?;
        params.parse::<Token![:]>()?;
        word(&params, "Address")?;
        end(&params)?;
        let block;
        braced!(block in input);
        word(&block, "storage")?;
        block.parse::<Token![::]>()?;
        word(&block, "set")?;
        let args;
        parenthesized!(args in block);
        let slot = key(&args)?;
        if owner != slot.as_str() {
            return Err(syn::Error::new(
                owner.span(),
                "address key must match constructor argument",
            ));
        }
        args.parse::<Token![,]>()?;
        word(&args, &slot)?;
        end(&args)?;
        block.parse::<Token![;]>()?;
        end(&block)?;
        Ok(Self {
            native: false,
            name: "__constructor".into(),
            args: vec![slot],
            body: Vec::new(),
            output: Output::Constructor,
            locals: 1,
            clauses: Vec::new(),
            effects: Effects::default(),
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
            } else if take_call(input, "auth", "require") {
                let args;
                parenthesized!(args in input);
                let owner = key(&args)?;
                end(&args)?;
                self.ops.push(Op::RequireAuth(owner));
            } else if take_call(input, "events", "emit") {
                let args;
                parenthesized!(args in input);
                let topic = key(&args)?;
                args.parse::<Token![,]>()?;
                self.expr(&args)?;
                end(&args)?;
                self.ops.push(Op::Emit(topic));
            } else if take_call(input, "storage", "set") {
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

fn take_call(input: ParseStream, namespace: &str, method: &str) -> bool {
    let look = input.fork();
    if word(&look, namespace).is_ok()
        && look.parse::<Token![::]>().is_ok()
        && word(&look, method).is_ok()
    {
        input.advance_to(&look);
        true
    } else {
        false
    }
}
