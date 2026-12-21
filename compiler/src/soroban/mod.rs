//! Typed Soroban dialect. All values crossing function boundaries use the
//! host's Val ABI. The compiler never invokes rustc on contract source.
#[cfg(feature = "compiler")]
mod abi;
#[cfg(feature = "compiler")]
mod backend;
#[cfg(feature = "compiler")]
mod client;
#[cfg(feature = "compiler")]
pub use client::{client, interface, Interface};
mod analysis;
pub use analysis::{analyze, host_functions, HostFunction, SourceAnalysis, StorageInfo};
mod frontend;
mod host;
mod parse;
#[cfg(feature = "compiler")]
mod proof;
mod types;
mod wrappers;
use wrappers::Wrapper;

#[cfg(feature = "compiler")]
use crate::{verifier::Contract, Checks, Compilation};
use std::collections::{BTreeMap, BTreeSet};
use types::{name, number, symbol, unsigned, Ty};

type Res<T> = Result<T, String>;

/// Keep legacy diagnostics when neither dialect accepts an unmarked file.
pub fn explicit(source: &str) -> bool {
    use syn::parse::Parser;
    let header = |input: syn::parse::ParseStream| {
        let attrs = input.call(syn::Attribute::parse_inner)?;
        input.parse::<proc_macro2::TokenStream>()?;
        Ok(attrs
            .iter()
            .any(|a| a.path().is_ident("soroban") || a.path().is_ident("no_std")))
    };
    header
        .parse_str(&crate::spec::normalize(source))
        .unwrap_or(false)
}
type Fields = Vec<(String, Ty)>;

#[derive(Default)]
struct Defs {
    names: types::Names,
    metadata: BTreeMap<String, String>,
    docs: BTreeMap<String, stellar_xdr::StringM<1024>>,
    variant_order: BTreeMap<String, Vec<String>>,
    contract: Option<String>,
    associated: BTreeSet<String>,
    environments: BTreeMap<String, String>,
    hidden: BTreeSet<String>,
    types: BTreeMap<String, Data>,
    defaults: BTreeMap<String, Expr>,
    storage: BTreeMap<String, Slot>,
    events: BTreeMap<String, Event>,
    clients: BTreeMap<String, Signature>,
    interfaces: BTreeMap<String, Signature>,
    functions: BTreeMap<String, Signature>,
    groups: BTreeMap<String, parse::Group>,
    views: BTreeSet<String>,
    constants: BTreeMap<String, (Ty, syn::Expr)>,
}

impl Defs {
    fn default_value(&self, ty: &Ty) -> Res<Expr> {
        if let Ty::Named(name) = ty {
            return self
                .defaults
                .get(name)
                .cloned()
                .ok_or_else(|| format!("no derived default for {name}"));
        }
        Expr::default_value(ty)
    }
}

enum Data {
    Struct(Fields),
    TupleStruct(Fields),
    Enum(BTreeMap<String, u32>, bool),
    Union(BTreeMap<String, Vec<Ty>>),
}

struct Event {
    prefixes: Vec<String>,
    format: stellar_xdr::ScSpecEventDataFormat,
    fields: Fields,
    topics: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyLayout {
    // The original dialect uses the storage declaration as its wire name.
    Declared,
    Executable,
    Symbol(String),
    Tagged(String),
    Direct,
}

#[derive(Clone)]
struct Slot {
    domain: i64,
    layout: KeyLayout,
    keys: Vec<Ty>,
    value: Ty,
}

#[derive(PartialEq, Eq)]
struct Signature {
    args: Fields,
    ret: Ty,
    public: bool,
}

// SDK input names omit Rust raw-identifier syntax and the leading
// underscores that suppress unused argument warnings. Local names stay
// intact for the implementation, proof clauses and diagnostics.
fn argument_name(key: &str, sdk: bool) -> &str {
    if sdk {
        key.strip_prefix("r#")
            .unwrap_or(key)
            .trim_start_matches('_')
    } else {
        key
    }
}

impl Signature {
    fn inputs(&self, sdk: bool) -> impl Iterator<Item = (&str, &Ty)> {
        self.args
            .iter()
            .map(move |(key, ty)| (argument_name(key, sdk), ty))
    }
}

struct Program {
    defs: Defs,
    methods: Vec<Method>,
}

#[derive(Clone)]
struct Method {
    name: String,
    locals: Vec<Ty>,
    code: Code,
    rules: Vec<Rule>,
    iteration: Option<Iteration>,
}

#[derive(Clone)]
struct Iteration {
    index: String,
    collection: u32,
    rules: Vec<Rule>,
}

#[derive(Clone)]
struct Rule {
    kind: String,
    line: usize,
    text: String,
    // Show the caller as well as the defining line in proof failures.
    applied: Option<String>,
    condition: Code,
    effects: Vec<Expected>,
    limits: Vec<Code>,
}

/// One position in a trace or a permitted storage key. A false guard
/// removes this position entirely, including its argument evaluation.
#[derive(Clone)]
struct Expected {
    when: Code,
    op: Op,
    args: Code,
}

/// Straight-line stack operations, with structured branching. Code for
/// specifications is kept separate and never executed by the guest.
type Code = Vec<Step>;

#[derive(Clone, Debug, PartialEq)]
enum Step {
    Get(u32),
    Set(u32),
    Drop,
    Call(Call),
    Invoke(String),
    If(Code, Code),
    While(Code, Code),
    Return,
    // Only available in a specification.
    Old(Code),
    Result,
    Response(usize),
}

#[derive(Clone, Debug, PartialEq)]
struct Expr {
    ty: Ty,
    code: Code,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Call {
    op: Op,
    args: Vec<Ty>,
    ret: Ty,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Optional {
    Arithmetic(String),
    Narrow(Ty),
    Lookup(String, Ty),
}
impl Optional {
    fn value_type<'a>(&'a self, receiver: &'a Ty) -> &'a Ty {
        match self {
            Self::Arithmetic(_) => receiver,
            Self::Narrow(t) | Self::Lookup(_, t) => t,
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Op {
    Literal(String),
    Data(Vec<u8>),
    CopyBytes(Vec<u8>),
    Accepts(Ty),
    // Canonical immediate Vals only. None denotes the unit value.
    IsVal(Option<bool>),
    Arithmetic(String),
    Optional(Optional),
    Convert,
    Representation,
    IntCast,
    Wrap,
    Check,
    Host(String),
    External(Invocation),
    Storage(String, String),
    Event(String),
    Guard(u32, Option<String>),
    Assert,
    Pack(Vec<String>),
    Field(String),
    Variant(String),
    IsSome,
    Unwrap,
    UnwrapError,
    IsContractError,
    ErrorCode,
    Or,
    Failure,
}

impl Op {
    fn category(&self) -> &'static str {
        match self {
            Op::Storage(_, id) if matches!(&**id, "get" | "lookup" | "get_or" | "has") => "reads",
            Op::Storage(..) => "modifies",
            Op::Host(id) if matches!(id.as_str(), "require_auth" | "require_auth_for_args") => {
                "requires_auth"
            }
            Op::Host(name) if name.starts_with("verify_sig_") => "validates",
            Op::Host(name)
                if matches!(
                    name.as_str(),
                    "authorize_as_curr_contract" | "delegate_account_auth"
                ) =>
            {
                "authorizes"
            }
            Op::Host(_) => "uses",
            Op::Event(_) => "emits",
            Op::External(_) => "calls",
            _ => "value",
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Invocation {
    method: Option<String>,
    fallible: bool,
    output: Ty,
}

impl Expr {
    fn one(ty: Ty, step: Step) -> Self {
        Self {
            ty,
            code: vec![step],
        }
    }

    fn call(op: Op, args: Vec<Expr>, ret: Ty) -> Self {
        let call = Call {
            op,
            args: args.iter().map(|a| a.ty.clone()).collect(),
            ret: ret.clone(),
        };
        let mut code = args.into_iter().flat_map(|a| a.code).collect::<Code>();
        code.push(Step::Call(call));
        Self { ty: ret, code }
    }

    fn optional(op: Optional, args: Vec<Expr>) -> Self {
        let value = op.value_type(&args[0].ty).clone();
        Self::call(Op::Optional(op), args, Ty::Option(Box::new(value)))
    }

    fn literal(ty: Ty, s: impl ToString) -> Self {
        Self::call(Op::Literal(s.to_string()), vec![], ty)
    }

    fn default_value(ty: &Ty) -> Res<Self> {
        match ty {
            Ty::Val => Ok(Self::call(Op::Convert, vec![Self::void()], Ty::Val)),
            Ty::Bool | Ty::Void | Ty::Option(_) => Ok(Self::literal(ty.clone(), 0)),
            t if t.primitive() => Ok(Self::literal(ty.clone(), 0)),
            _ => Err(format!("no supported default for {ty:?}")),
        }
    }

    fn void() -> Self {
        Self::literal(Ty::Void, 0)
    }

    fn expect(self, expected: &Ty) -> Res<Self> {
        if expected == &self.ty {
            return Ok(self);
        }
        self.ty.wire_safe()?;
        if matches!(expected, Ty::Val)
            || matches!(
                (&self.ty, expected),
                (Ty::BytesN(_), Ty::Bytes) | (Ty::Address, Ty::MuxedAddress)
            )
        {
            return Ok(Self::call(Op::Convert, vec![self], expected.clone()));
        }
        Err(format!("expected {expected:?}, got {:?}", self.ty))
    }
}

fn build(source: &str) -> Res<Program> {
    let file = syn::parse_str::<parse::File>(&crate::spec::normalize(source))
        .map_err(|e| crate::compiler::parse_error(source, e))?;
    let (mut defs, bodies) = file.declarations()?;
    for (qualified, expected) in &defs.interfaces {
        let (_, method) = qualified.split_once("::").unwrap();
        match defs.functions.get(method) {
            Some(actual)
                if actual.public
                    && actual.ret == expected.ret
                    && actual
                        .inputs(defs.contract.is_some())
                        .eq(expected.inputs(defs.contract.is_some())) => {}
            Some(actual) if actual.public => {
                return Err(format!(
                    "{qualified} requires the same argument names, types and return type"
                ));
            }
            _ => return Err(format!("missing public implementation of {qualified}")),
        }
    }
    if !bodies.iter().any(|f| f.public) {
        return Err(
            "expected at least one public contract method. Use #[contractimpl] on the impl block"
                .into(),
        );
    }
    let methods = frontend::methods(&mut defs, &bodies)?;
    #[cfg(feature = "compiler")]
    if defs.contract.is_some() {
        abi::select_exports(&mut defs, &methods);
    }
    Ok(Program { defs, methods })
}

#[cfg(feature = "compiler")]
pub fn compile(source: &str, verify: bool, skip: bool, target: Option<&str>) -> Res<Compilation> {
    let program = build(source)?;
    let wasm = backend::emit(&program)?;
    let checks = if !skip && (verify || program.methods.iter().any(|m| !m.rules.is_empty())) {
        let (rattle_source, calls) = proof::model(&program, target)?;
        Some(Checks {
            rattle_source,
            calls,
            target: target.map(str::to_owned),
            contracts: vec![Contract {
                name: "soroban".into(),
                args: vec![],
                keys: vec![],
                clauses: vec![],
                effects: Default::default(),
                typed: Some(source.to_owned()),
            }],
        })
    } else {
        None
    };
    Ok(Compilation {
        wasm,
        checks,
        canonical: true,
    })
}

#[cfg(feature = "compiler")]
pub fn verify(
    wasm: &[u8],
    specs: &[Contract],
    scope: crate::verifier::Scope<'_>,
    report: Option<crate::report::Report>,
) -> crate::verifier::Result<()> {
    let [spec] = specs else {
        return Err("expected a single typed module specification".into());
    };
    if spec.name != "soroban"
        || !spec.args.is_empty()
        || !spec.keys.is_empty()
        || !spec.clauses.is_empty()
        || !spec.effects.is_empty()
    {
        return Err("mixed contract specification formats".into());
    }
    let program = build(spec.typed.as_ref().unwrap())?;
    proof::verify(program, wasm, specs, scope, report)
}
