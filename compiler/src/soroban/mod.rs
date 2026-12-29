//! Typed Soroban dialect. All values crossing function boundaries use the
//! host's Val ABI. This direct backend never invokes rustc on dialect source.
#[cfg(feature = "compiler")]
mod abi;
#[cfg(feature = "compiler")]
mod artifact;
#[cfg(feature = "compiler")]
pub use artifact::{inspect_sdk_wasm, SdkArtifact};
#[cfg(feature = "compiler")]
mod backend;
#[cfg(feature = "compiler")]
mod client;
#[cfg(feature = "compiler")]
pub(crate) use client::imported_source;
#[cfg(feature = "compiler")]
pub use client::{client, interface, Interface};
mod analysis;
pub use analysis::{analyze, host_functions, HostFunction, SourceAnalysis, StorageInfo};
mod frontend;
mod generic;
mod host;
mod invariant;
mod parse;
#[cfg(feature = "compiler")]
mod proof;
#[cfg(feature = "compiler")]
pub mod review;
mod schema;
mod types;
mod unicode;
use unicode::Unicode;
mod wrappers;
use wrappers::Wrapper;

#[cfg(feature = "compiler")]
use crate::{verifier::Contract, Checks, Compilation};
use std::collections::{BTreeMap, BTreeSet};
use types::{name, number, symbol, unsigned, Ty};

type Res<T> = Result<T, String>;

// Keep these distinct from rsver, rssdkver and cliver. The direct backend
// does not use the Rust SDK or Stellar CLI to emit the guest.
const BUILD_METADATA: [(&str, &str); 2] = [
    ("rattlever", crate::COMPILER_VERSION),
    ("sdkcompat", crate::SDK_COMPATIBILITY_VERSION),
];

/// Keep legacy diagnostics when neither dialect accepts an unmarked file.
pub fn explicit(source: &str) -> bool {
    use syn::parse::Parser;
    let header = |input: syn::parse::ParseStream| {
        let attrs = input.call(syn::Attribute::parse_inner)?;
        input.parse::<proc_macro2::TokenStream>()?;
        Ok(attrs.iter().any(|a| {
            a.path().is_ident("soroban") || a.path().is_ident("no_std") || parse::guest_header(a)
        }))
    };
    header
        .parse_str(&crate::spec::normalize(source))
        .unwrap_or(false)
}
type Fields = Vec<(String, Ty)>;

// Source type → destination type → applicable SDK method → private guest body.
type Conversions = BTreeMap<Ty, BTreeMap<Ty, BTreeMap<&'static str, String>>>;

#[derive(Default)]
struct Defs {
    #[cfg(feature = "compiler")]
    optimization: crate::manifest::OptimizationGoal,
    conversions: Conversions,
    codec_templates: Vec<parse::ConversionTemplate>,
    // Available before signatures are parsed, including aliases that
    // project an error from a conversion declared later in the file.
    conversion_errors: BTreeMap<String, Ty>,
    names: types::Names,
    metadata: BTreeMap<String, String>,
    docs: BTreeMap<String, stellar_xdr::StringM<1024>>,
    variant_order: BTreeMap<String, Vec<String>>,
    // The marked unit case is a Rust construction rule. It is never
    // serialized as an extra variant or a separate specification entry.
    enum_defaults: BTreeMap<String, String>,
    contracts: BTreeSet<String>,
    origins: schema::Origins,
    associated: BTreeMap<String, String>,
    inherent: parse::receivers::Methods,
    // Implicit guest input name and whether the function receives &Env.
    environments: BTreeMap<String, (String, bool)>,
    hidden: BTreeSet<String>,
    types: BTreeMap<String, Data>,
    tagged_records: BTreeSet<String>,
    local_enums: BTreeMap<String, parse::enums::Layout>,
    storage: BTreeMap<String, Slot>,
    events: BTreeMap<String, Event>,
    client_types: BTreeSet<String>,
    // A client alias has one canonical owner and may forward its lifetime.
    client_aliases: BTreeMap<String, (String, bool)>,
    clients: BTreeMap<String, Signature>,
    builders: BTreeMap<String, Signature>,
    spec_functions: BTreeMap<String, Signature>,
    interfaces: BTreeMap<String, Signature>,
    functions: BTreeMap<String, Signature>,
    templates: BTreeMap<String, parse::Body>,
    helpers: BTreeMap<String, frontend::Helper>,
    copies: BTreeSet<String>,
    groups: BTreeMap<String, parse::Group>,
    invariant_declarations: Vec<parse::Clause>,
    invariants: Vec<invariant::Claim>,
    views: BTreeSet<String>,
    key_constructors: BTreeSet<String>,
    constants: BTreeMap<String, (Ty, syn::Expr)>,
    trait_constants: BTreeMap<String, Expr>,
    static_strings: BTreeSet<String>,
}

impl Defs {
    // SDK IntoVal on Some(Val) or Ok(Val) forwards the underlying word,
    // even when it is Void or Error. The static shorthand keeps its guard.
    fn forwards_val(&self, ty: &Ty) -> bool {
        !self.contracts.is_empty()
            && matches!(ty, Ty::Option(t) | Ty::Result(t, _) if **t == Ty::Val)
    }

    // A contract record is built with Rust fields and converted when it
    // crosses an SDK boundary. Retain the original record name in the ABI.
    fn tagged_record(&self, name: &str) -> bool {
        self.tagged_records.contains(name)
    }

    // Preserve the declared Option/Result shape around an owned record.
    // SDK collections stay lazy wire objects, including their elements.
    fn record_shape(&self, ty: &Ty, local: bool) -> Option<Ty> {
        match ty {
            Ty::Named(n) if local && self.tagged_record(n) => Some(Ty::LocalRecord(n.clone())),
            Ty::LocalRecord(n) if !local && self.tagged_record(n) => {
                Some(self.names.record(n)).filter(|wire| wire != ty)
            }
            Ty::Option(t) => self.record_shape(t, local).map(|t| Ty::Option(Box::new(t))),
            Ty::Result(t, e) => self
                .record_shape(t, local)
                .map(|t| Ty::Result(Box::new(t), e.clone())),
            // A checked lookup can add a second presence bit or an
            // opaque error. These outer wrappers never cross the ABI.
            Ty::LocalOption(t) if local => self
                .record_shape(t, true)
                .map(|t| Ty::LocalOption(Box::new(t))),
            Ty::LocalResult(t, e) if local => self
                .record_shape(t, true)
                .map(|t| Ty::LocalResult(Box::new(t), e.clone())),
            _ => None,
        }
    }

    fn enum_layout<'a>(&'a self, ty: &'a Ty) -> Option<&'a parse::enums::Layout> {
        match ty {
            Ty::LocalEnum(name) => self.local_enums.get(name),
            Ty::GenericEnum(sum) => Some(&sum.layout),
            _ => None,
        }
    }

    // Tuple fields and variant payloads have the same Rust-to-wire
    // boundary as named fields. A wire member keeps its declared type.
    fn record_member(&self, owner: &Ty, ty: &Ty) -> Ty {
        if matches!(owner, Ty::LocalRecord(n) if self.tagged_record(n)) {
            if self.forwards_val(ty) {
                return ty.clone().local(self);
            }
            if let Some(local) = self.record_shape(ty, true) {
                return local;
            }
        }
        ty.clone()
    }

    fn record_fields(&self, ty: &Ty) -> Option<(std::borrow::Cow<'_, Fields>, bool)> {
        use std::borrow::Cow;
        match ty {
            Ty::GenericRecord(record) => Some((Cow::Owned(record.layout(ty)), record.named)),
            Ty::Named(n) | Ty::LocalRecord(n) => match self.types.get(n)? {
                Data::Struct(f) | Data::TupleStruct(f)
                    if matches!(ty, Ty::LocalRecord(_)) && self.tagged_record(n) =>
                {
                    let local = f
                        .iter()
                        .map(|(k, t)| (k.clone(), self.record_member(ty, t)))
                        .collect();
                    Some((Cow::Owned(local), matches!(self.types[n], Data::Struct(_))))
                }
                Data::Struct(f) => Some((Cow::Borrowed(f), true)),
                Data::TupleStruct(f) => Some((Cow::Borrowed(f), false)),
                _ => None,
            },
            _ => None,
        }
    }

    fn default_value(&self, ty: &Ty) -> Res<Expr> {
        self.default_at(ty, 0, &mut 16_384)
    }

    // Count expanded values, including generic and boxed children. A
    // depth check alone cannot bound a tree of repeated pairs, while
    // Box<Self> can recur through a single child without an exit.
    fn default_at(&self, ty: &Ty, depth: u32, budget: &mut u32) -> Res<Expr> {
        if depth >= 64 || *budget == 0 {
            return Err("recursive or excessively large default value".into());
        }
        *budget -= 1;
        let mut child = |t: &Ty| self.default_at(t, depth + 1, budget);
        if let Ty::Boxed(t) = ty {
            return Ok(child(t)?.array_view(ty.clone()));
        }
        if let Ty::GenericRecord(record) = ty {
            return record.default_value(self, ty, child);
        }
        if let Ty::Tuple(fields) = ty {
            return Ok(Expr::call(
                Op::Pack(vec![]),
                fields.iter().map(child).collect::<Res<_>>()?,
                ty.clone(),
            ));
        }
        if let Ty::Array(t, n) = ty {
            if *n > 32 {
                return Err("derive Default for arrays up to 32 items".into());
            }
            let items = (0..*n).map(|_| child(t)).collect::<Res<_>>()?;
            return Ok(frontend::array_pack(*t.clone(), items));
        }
        if let Some(layout) = self.enum_layout(ty) {
            let id = layout
                .default
                .as_ref()
                .ok_or("no derived default for local enum")?;
            return Ok(layout.pack(ty, &layout.cases[id], vec![]));
        }
        if let Ty::Named(name) | Ty::LocalRecord(name) = ty {
            if let Some(id) = self.enum_defaults.get(name) {
                // Use the same discriminant or symbol as an explicit
                // constructor, including a contract error's actual code.
                return Ok(if let Data::Enum(codes, _) = &self.types[name] {
                    Expr::literal(ty.clone(), codes[id])
                } else {
                    Expr::call(Op::Variant(id.clone()), vec![], ty.clone())
                });
            }
            let Some((fields, named)) = self
                .record_fields(ty)
                .filter(|_| self.names.record_defaults.contains(name))
            else {
                return Err(format!("no derived default for {name}"));
            };
            let mut values = vec![];
            let mut names = vec![];
            for (id, t) in fields.iter() {
                if named {
                    names.push(id.clone());
                }
                values.push(child(t)?);
            }
            return Ok(Expr::call(Op::Pack(names), values, ty.clone()));
        }
        Expr::default_value(ty)
    }
}

#[derive(Debug, PartialEq)]
enum Data {
    Struct(Fields),
    TupleStruct(Fields),
    Enum(BTreeMap<String, u32>, bool),
    Union(BTreeMap<String, Vec<Ty>>),
}

#[derive(Default)]
struct EventBorrows {
    fields: BTreeSet<String>,
    // Option<&T> borrows only its payload. Unlike &Option<T>, projecting
    // this field produces an owned option, including when it is empty.
    optional: BTreeSet<String>,
    permanent: BTreeSet<String>,
    // Each lifetime argument can impose additional 'static requirements
    // on its own fields and on those whose lifetimes outlive it.
    parameters: Vec<BTreeSet<String>>,
}

struct Event {
    unit: bool,
    borrows: EventBorrows,
    sparse: bool,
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
    // Composite keys are already encoded as one SDK value. Vectors and
    // maps have distinct ledger tags even when their entries look alike.
    Vector,
    Map,
    Direct,
}

#[derive(Clone, Debug)]
struct Slot {
    domain: i64,
    layout: KeyLayout,
    keys: Vec<Ty>,
    value: Ty,
}

impl Slot {
    // The SDK checks the payload of an existing entry at the type of
    // this call. The outer lookup option denotes ledger presence only.
    fn read_type<'a>(&'a self, method: &str, ret: &'a Ty) -> &'a Ty {
        match (method, ret) {
            ("lookup", Ty::Option(item) | Ty::LocalOption(item)) => item,
            ("get" | "get_or", _) => ret,
            _ => &self.value,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Signature {
    args: Fields,
    // Shared references are erased from the value signature.
    // A storage FnOnce receives its sole argument by value.
    borrows_input: bool,
    ret: Ty,
    // The SDK emits one Void output for an explicit `-> ()`, none
    // for an implicit unit return. Both methods return the same Val.
    has_output: bool,
    // The generated Rust client unwraps only a syntactic Result<T, E>.
    // This is independent of the resolved wire type and contract spec.
    client_result: bool,
    // A named, standalone SDK client trait describes a Rust conversion
    // at the call site. It publishes no contract specification.
    client_wrapper: bool,
    public: bool,
}

// SDK input names omit Rust raw-identifier syntax and the leading
// underscores that suppress unused argument warnings. Local names stay
// intact for the implementation, proof clauses and diagnostics.
fn argument_name(key: &str, sdk: bool) -> &str {
    let key = key.strip_prefix("r#").unwrap_or(key);
    if sdk {
        key.trim_start_matches('_')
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
    // Retain the original instructions so the induction check compares
    // the actual optimized method with every step of the source loop.
    #[cfg(feature = "compiler")]
    sum_source: Option<Code>,
}

#[derive(Clone)]
struct Iteration {
    index: String,
    // A vector argument, or the first scratch slot for the authenticated
    // invocation's delegated signer snapshot.
    collection: u32,
    kind: Traversal,
    rules: Vec<Rule>,
    next: Option<Box<Iteration>>,
}

#[derive(Clone, Eq, PartialEq)]
enum Traversal {
    Independent,
    Delegated,
    Membership,
    Signatures,
    Pairs { inner: String, remaining: u32 },
    Policy { map: Ty, slot: Option<u32> },
}

impl Iteration {
    fn delegated_signers() -> Expr {
        Expr::call(
            Op::Host("get_delegated_signers_for_current_auth_check".into()),
            vec![],
            Ty::Vec(Box::new(Ty::Address)),
        )
    }
}

#[derive(Clone)]
struct Rule {
    kind: String,
    lemmas: BTreeSet<Lemma>,
    line: usize,
    text: String,
    // Show the caller as well as the defining line in proof failures.
    applied: Option<String>,
    bindings: Vec<String>,
    expansions: Vec<String>,
    condition: Code,
    effects: Vec<Expected>,
    limits: Vec<Code>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum Lemma {
    Price,
    Transfer,
}

/// One position in a trace or a permitted storage key. A false guard
/// removes this position entirely, including its argument evaluation.
#[derive(Clone, Debug)]
struct Expected {
    reply: Option<String>,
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
    // Executes the guard once more after the last allowed body.
    // This also retains the exact bound for a compact Wasm back edge.
    Bounded(Code, Code, u32),
    // Local control flow. The depth counts enclosing result blocks only,
    // independent of the Wasm labels introduced by if or loop lowering.
    Block(Code),
    Leave(u32),
    Return,
    // Only available in a specification.
    Old(Code),
    Result,
    Response(usize),
}

// Reference expansion for proving finite loops and giving each
// allocating body instance its own private memory interval.
fn unroll(test: &Code, body: &Code, limit: u32) -> Code {
    let mut tail = test.clone();
    let fail = Expr::call(Op::Assert, vec![Expr::literal(Ty::Bool, 0)], Ty::Void);
    tail.push(Step::If(fail.code, Expr::void().code));
    for _ in 0..limit {
        let mut step = body.clone();
        step.push(Step::Drop);
        step.extend(tail);
        tail = test.clone();
        tail.push(Step::If(step, Expr::void().code));
    }
    tail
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
enum Wire {
    FromPayload,
    Payload,
    Tag,
    Object,
    Good,
    ShallowEq,
}

// Each operation consumes a byte, or two bytes for case equality.
// Only the escape width returns a u32 instead of a bool or a byte.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum AsciiOp {
    IsAscii,
    IsLowercase,
    IsUppercase,
    IsAlphabetic,
    IsAlphanumeric,
    IsDigit,
    IsHexDigit,
    IsGraphic,
    IsPunctuation,
    IsControl,
    IsWhitespace,
    ToLower,
    ToUpper,
    EqualIgnoreCase,
    EscapeWidth,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum BitOp {
    Ascii(AsciiOp),
    Rotate { left: bool },
    UnicodeWidth,
    EscapeAt,
    // Signed primitive compared with a literal zero.
    Sign { nonnegative: bool },
    Root,
    Log,
    // Fixed bases share the positive-input check and return Option<u32>.
    CheckedLog { decimal: bool },
    Population,
    Leading,
    Trailing,
    ReverseBits,
    SwapBytes,
    EncodeLe,
    DecodeLe,
    // U16 or U32, low byte first. Return 4 * valid_up_to + error_len.unwrap_or(0).
    Utf8Prefix,
}

// Template positions are in display order. The same authorization
// decode may supply several positions through local aliases.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum DebugField {
    List,
    Arguments { order: usize, ty: Ty },
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Render {
    // Soroban Debug uses the exact guest-side Val, including the
    // relative handle for object-backed numeric values.
    Val,
    ValList,
    ValLists(usize),
    AuthLists(Vec<DebugField>),
    AuthArgs(Ty),
    Decimal { signed: bool },
    Wide(Ty),
    Bytes { array: bool },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum CarryPart {
    Pair,
    Low,
    High,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Op {
    Render(Render),
    Bits(BitOp),
    Unicode(Unicode),
    Tally(String),
    SdkNeg(Wrapper),
    Wire(Wire),
    Literal(String),
    Data(Vec<u8>),
    // Symbol::short never falls back to an object or a host error.
    SymbolFromText {
        short: bool,
    },
    CopyBytes(Vec<u8>),
    CopySlice,
    // Push the already serialized items of a Rust slice, in order.
    ExtendSlice,
    // Materialize a fresh SDK object from a typed array, before retyping.
    FreshVector,
    // Copy the live bytes of a reusable Rust input at an SDK constructor.
    FreshBytes,
    Accepts(Ty),
    // Canonical immediate Vals only. None denotes the unit value.
    IsVal(Option<bool>),
    Arithmetic(String),
    CarryProduct(CarryPart),
    #[cfg(feature = "compiler")]
    CarrySum {
        subtract: bool,
        part: CarryPart,
    },
    #[cfg(feature = "compiler")]
    CheckedRangeSum,
    Optional(Optional),
    Convert,
    Representation,
    IntCast,
    Wrap,
    Check,
    Host(String),
    // Keep the caller's requested host operation, including the SDK's
    // unchecked index error when the input is a newly constructed object.
    ExplicitHost(String),
    External(Invocation),
    Storage(String, String),
    Event(String),
    // Events::publish supplies the topic vector and data directly. It has
    // no named SDK event definition or contractspec entry.
    Publish,
    // A constant guard carries the code. Dynamic guards take a complete
    // Error word as their second argument on the failing path. Keep the
    // originating enum name for the SDK spec-shaking rule in either case.
    Guard(Option<u32>, Option<String>),
    Assert,
    Pack(Vec<String>),
    Field(String),
    Variant(String),
    IsSome,
    Unwrap,
    UnwrapError,
    IsContractError,
    MakeError(u32),
    ErrorIs(u32),
    ErrorCode,
    Or,
    Failure,
}

impl Op {
    fn renewal(&self) -> bool {
        matches!(self, Op::Storage(_, id) if matches!(id.as_str(), "extend_ttl" | "extend_ttl_v2"))
    }

    // The choice of lowering must not change the meaning of a `uses`
    // declaration. Bare function names and explicit calls name the same
    // operation in the recorded effect trace.
    fn into_effect(self) -> Self {
        match self {
            Self::ExplicitHost(name) => Self::Host(name),
            op => op,
        }
    }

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
            Op::Host(_) | Op::ExplicitHost(_) => "uses",
            Op::Event(_) | Op::Publish => "emits",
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
        Self::call(Op::Optional(op), args, value.optional())
    }

    fn literal(ty: Ty, s: impl ToString) -> Self {
        Self::call(Op::Literal(s.to_string()), vec![], ty)
    }

    fn default_value(ty: &Ty) -> Res<Self> {
        match ty {
            Ty::OwnedText => Ok(frontend::empty_heap(&Ty::U8).array_view(Ty::OwnedText)),
            Ty::Char => Ok(Self::literal(Ty::U32, 0).array_view(Ty::Char)),
            Ty::HeapVec(t) => Ok(frontend::empty_heap(t)),
            Ty::HeapDeque(t) | Ty::HeapList(t) | Ty::BinaryHeap(t) => {
                Ok(frontend::empty_heap(t).array_view(ty.clone()))
            }
            Ty::HeapMap(..) | Ty::HeapSet(_) => {
                Ok(
                    Self::call(Op::Host("map_new".into()), vec![], ty.tree_repr())
                        .array_view(ty.clone()),
                )
            }
            Ty::Val => Ok(Self::call(Op::Convert, vec![Self::void()], Ty::Val)),
            Ty::Bool | Ty::Void | Ty::Option(_) => Ok(Self::literal(ty.clone(), 0)),
            Ty::LocalOption(_) => Ok(Self::call(
                Op::Pack(vec![]),
                vec![Self::literal(Ty::Bool, 0), Self::void()],
                ty.clone(),
            )),
            Ty::Wrapping(t) | Ty::Saturating(t) => {
                Ok(Self::literal(*t.clone(), 0).array_view(ty.clone()))
            }
            t if t.primitive() => Ok(Self::literal(ty.clone(), 0)),
            _ => Err(format!("no supported default for {ty:?}")),
        }
    }

    fn void() -> Self {
        Self::literal(Ty::Void, 0)
    }

    // Converting a fresh array back into its backing object needs no
    // extra helper. Keep other changes of representation explicit.
    fn array_view(mut self, target: Ty) -> Self {
        if matches!(self.code.last(),Some(Step::Call(c)) if c.op==Op::Representation && c.args.first()==Some(&target))
        {
            self.code.pop();
            self.ty = target;
            return self;
        }
        Self::call(Op::Representation, vec![self], target)
    }

    fn expect(self, expected: &Ty) -> Res<Self> {
        if expected == &self.ty {
            return Ok(self);
        }
        if matches!((&self.ty,expected),
            (Ty::Array(t,a),Ty::BytesN(b)) | (Ty::BytesN(a),Ty::Array(t,b)) if **t==Ty::U8 && a==b)
            || matches!((&self.ty,expected),(Ty::Array(t,_), Ty::Bytes) if **t==Ty::U8)
        {
            return Ok(self.array_view(expected.clone()));
        }
        if matches!((&self.ty,expected),(Ty::Text(a),Ty::Text(b)) if a<=b) {
            return Ok(self.array_view(expected.clone()));
        }
        if matches!(self.ty, Ty::Text(_)) && expected == &Ty::String {
            return Ok(Expr::call(
                Op::Host("bytes_to_string".into()),
                vec![self.array_view(Ty::Bytes)],
                Ty::String,
            ));
        }
        // SDK byte arguments already use a U32Val on the wire.
        if self.ty == Ty::U8 && *expected == Ty::U32 {
            return Ok(Self::call(Op::IntCast, vec![self], Ty::U32));
        }
        if matches!(expected, Ty::Val)
            || matches!(
                (&self.ty, expected),
                (Ty::BytesN(_), Ty::Bytes) | (Ty::Address, Ty::MuxedAddress)
            )
        {
            self.ty.wire_safe()?;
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
                        .inputs(!defs.contracts.is_empty())
                        .eq(expected.inputs(!defs.contracts.is_empty())) =>
            {
                if expected.has_output != actual.has_output {
                    let required = if expected.has_output {
                        "an explicit `-> ()` (one Void output)"
                    } else {
                        "an implicit unit return (no outputs)"
                    };
                    return Err(format!(
                        "{qualified} requires {required} in its Soroban spec"
                    ));
                }
            }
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
    let methods = frontend::methods(&mut defs, bodies)?;
    defs.invariants = invariant::check(&defs)?;
    #[cfg(feature = "compiler")]
    if !defs.contracts.is_empty() {
        abi::select_exports(&mut defs, &methods);
    }
    Ok(Program { defs, methods })
}

#[cfg(feature = "compiler")]
pub fn compile(
    source: &str,
    verify: bool,
    skip: bool,
    target: Option<&str>,
    optimization: crate::manifest::OptimizationGoal,
) -> Res<Compilation> {
    let mut program = build(source)?;
    program.defs.optimization = optimization;
    proof::lower_sums(&mut program);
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
                optimization,
            }],
        })
    } else {
        None
    };
    frontend::constants::simplify(&mut program);
    backend::forward_rows(&mut program);
    let wasm = backend::emit(&program)?;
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
    let program = prepared(specs)?;
    proof::verify(program, wasm, specs, scope, report, None, None).map(|_| ())
}

#[cfg(feature = "compiler")]
fn prepared(specs: &[Contract]) -> crate::verifier::Result<Program> {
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
    let mut program = build(spec.typed.as_deref().ok_or("expected a typed module")?)?;
    program.defs.optimization = spec.optimization;
    proof::lower_sums(&mut program);
    frontend::constants::simplify(&mut program);
    backend::forward_rows(&mut program);
    Ok(program)
}

#[cfg(all(feature = "compiler", test))]
#[path = "../../tests/internal/batch_calls.rs"]
mod batch_calls_tests;

#[cfg(all(feature = "compiler", test))]
#[path = "../../tests/support/isolated.rs"]
mod isolated;
