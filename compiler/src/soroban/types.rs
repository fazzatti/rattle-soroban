//! Source types and their standard Soroban interface descriptions.
use super::*;
use stellar_xdr::{self as x, ScSpecTypeDef as D};
mod trees;
pub(super) use trees::Tree;

// Zero-sized Rust conversion errors share one physical Void word.
// Their distinct source types determine Result compatibility and '?'.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConversionKind {
    Infallible,
    Sdk,
    TryFromIntError,
    TryFromCharError,
    CharTryFromError,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ty {
    Void,
    Bool,
    Char,
    Surrogate,
    Val,
    Error,
    // An unrecognized contract error or host abort, only inside a try_call.
    InvokeError,
    // XDR constructors are local. A ScError stores an SDK Error word.
    // Unit codec errors store a private u32 class until conversion.
    ScError,
    CodecError,
    // SDK conversion errors have no guest payload.
    // Keep these distinct from a source-level Result<T, ()>.
    OpaqueError,
    ConversionError(ConversionKind),
    Ordering,
    DisjointError,
    Curve(Wrapper),
    // Rust's sub-word types are local. Their physical registers use
    // canonical 32-bit Vals, with the narrow range preserved separately.
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    U128,
    I128,
    U256,
    I256,
    Timepoint,
    Duration,
    Address,
    // Local address_payload::AddressPayload, carried as canonical XDR.
    AddressPayload,
    // Canonical, static Alloy ABI bytes. None is a Soroban wire type.
    SolStruct(String),
    SolBytes32,
    SolUint256,
    MuxedAddress,
    Bytes,
    BytesN(u32),
    // The SDK buffer retains its actual byte length and a const capacity.
    // It can expose a shared Rust slice, never the unused capacity.
    BytesBuffer(u32),
    Array(Box<Ty>, u32),
    // A dynamic local view carries the maximum length of its backing
    // array. Its actual length comes from the selected host object.
    Slice(Box<Ty>, u32),
    // Growable Rust storage has no SDK type or statically known bound.
    HeapVec(Box<Ty>),
    HeapDeque(Box<Ty>),
    HeapList(Box<Ty>),
    BinaryHeap(Box<Ty>),
    // An owned, sized value. The pointee already occupies a single
    // compiler word. Its address is never materialized or observable.
    Boxed(Box<Ty>),
    // Pin<Box<T>> retains its distinct source identity. Only concrete
    // movable pointees are representable by this compiler.
    Pinned(Box<Ty>),
    // An erased Box stores one statically known type. The flag retains
    // pointer-sized integer identity on a 32-bit target.
    AnyBox(Box<Ty>, bool),
    HeapMap(Box<Ty>, Box<Ty>),
    HeapSet(Box<Ty>),
    // A local str is a known UTF-8 sequence in byte storage. Each
    // Utf8Chunk holds a valid prefix and the following invalid bytes.
    Text(u32),
    // Rust alloc::string::String owns a mutable sequence of valid UTF-8
    // bytes. The SDK String below is a separate host object.
    OwnedText,
    CowText,
    BoxedText,
    FromUtf8Error,
    FromUtf16Error,
    Utf8Chunk(u32),
    Utf8Error,
    String,
    Symbol,
    Vec(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    Option(Box<Ty>),
    Result(Box<Ty>, Box<Ty>),
    // Local-only SDK results carry a success bit alongside a payload.
    // Neither ConversionError nor a binary-search insertion point is a
    // Soroban contract error.
    LocalResult(Box<Ty>, Box<Ty>),
    // Option<()> and Option<Option<T>> need an independent presence bit.
    LocalOption(Box<Ty>),
    // An ordinary Rust record has a private layout, never an SDK UDT.
    LocalRecord(String),
    LocalEnum(String),
    GenericEnum(std::sync::Arc<generic::Sum>),
    GenericRecord(std::sync::Arc<generic::Record>),
    Named(String),
    // A local Rust refinement. The integer and its NonZero wrapper
    // occupy the same word, but their operators are distinct.
    NonZero(Box<Ty>),
    Wrapping(Box<Ty>),
    Saturating(Box<Ty>),
    ParseIntError,
    ParseBoolError,
    ParseCharError,
    IntErrorKind,
}

#[derive(Default)]
pub(super) struct Names {
    pub local_records: BTreeSet<String>,
    pub pointer_values: BTreeSet<String>,
    pub local_enums: BTreeMap<String, parse::enums::Template>,
    pub local_traits: BTreeMap<String, BTreeMap<String, syn::Generics>>,
    pub associated: BTreeMap<(String, String), BTreeMap<String, syn::Type>>,
    pub records: BTreeMap<String, syn::ItemStruct>,
    pub record_defaults: BTreeSet<String>,
    pub record_clones: BTreeSet<String>,
    pub sdk_extensions: BTreeSet<String>,
    pub solidity: BTreeMap<String, Fields>,
    pub aliases: BTreeMap<String, syn::Type>,
    pub parameterized: BTreeMap<String, syn::ItemType>,
    pub error_enum: bool,
    pub declares_sc_error: bool,
}

pub(super) fn alloc_box(p: &syn::Path) -> bool {
    p.segments.len() >= 3
        && p.segments[0].ident == "alloc"
        && p.segments[0].arguments.is_none()
        && p.segments[1].ident == "boxed"
        && p.segments[1].arguments.is_none()
        && p.segments[2].ident == "Box"
}

pub(super) fn alloc_string(p: &syn::Path) -> bool {
    p.segments.len() >= 3
        && p.segments[0].ident == "alloc"
        && p.segments[1].ident == "string"
        && p.segments[2].ident == "String"
        && p.segments.iter().take(3).all(|s| s.arguments.is_none())
}

pub(super) fn alloc_heap(p: &syn::Path) -> bool {
    alloc_collection(p, "BinaryHeap")
}

pub(super) fn alloc_list(p: &syn::Path) -> bool {
    alloc_collection(p, "LinkedList")
}

pub(super) fn alloc_deque(p: &syn::Path) -> bool {
    alloc_collection(p, "VecDeque")
}

fn alloc_collection(p: &syn::Path, name: &str) -> bool {
    p.segments.len() >= 3
        && p.segments[0].ident == "alloc"
        && p.segments[0].arguments.is_none()
        && p.segments[1].ident == "collections"
        && p.segments[1].arguments.is_none()
        && p.segments[2].ident == name
}

pub(super) fn alloc_vec(p: &syn::Path) -> bool {
    p.segments.len() >= 3
        && p.segments[0].ident == "alloc"
        && p.segments[0].arguments.is_none()
        && p.segments[1].ident == "vec"
        && p.segments[1].arguments.is_none()
        && p.segments[2].ident == "Vec"
}

impl Names {
    pub fn sdk_implementation(&self, trait_name: &str, owner: &str) -> bool {
        self.sdk_extensions.contains(trait_name)
            && self
                .local_traits
                .get(trait_name)
                .is_some_and(|implementations| implementations.contains_key(owner))
    }

    pub fn owner_generics(&self, name: &str) -> Option<&syn::Generics> {
        let alias = self.identity_alias(name);
        let name = alias.as_deref().unwrap_or(name);
        self.records
            .get(name)
            .map(|record| &record.generics)
            .or_else(|| self.local_enums.get(name).map(|sum| &sum.generics))
            .filter(|g| !g.params.is_empty())
    }

    pub fn record(&self, name: &str) -> Ty {
        if self.local_enums.contains_key(name) {
            Ty::LocalEnum(name.into())
        } else if self.local_records.contains(name) {
            Ty::LocalRecord(name.into())
        } else if self.solidity.contains_key(name) {
            Ty::SolStruct(name.into())
        } else if name == "ScError" && !self.declares_sc_error {
            // A private result signature needs the concrete error
            // before we decide whether it can use the SDK error tag.
            Ty::ScError
        } else {
            Ty::Named(name.into())
        }
    }

    pub fn parse(&self, input: &syn::Type) -> Res<Ty> {
        self.expand(input, 0, &mut 4096)
    }

    // Aliases are transparent. Bound both depth and total expanded size in
    // case definitions are recursive or duplicate the same tuple repeatedly.
    fn expand(&self, input: &syn::Type, depth: usize, left: &mut usize) -> Res<Ty> {
        if depth >= 48 || *left == 0 {
            return Err("recursive or excessively large type alias".into());
        }
        *left -= 1;
        let mut parse = |t: &syn::Type| self.expand(t, depth + 1, left);
        match input {
            syn::Type::Array(a) => {
                return Ok(Ty::Array(Box::new(parse(&a.elem)?), unsigned(&a.len)?));
            }
            syn::Type::Tuple(t) if t.elems.is_empty() => return Ok(Ty::Void),
            syn::Type::Tuple(t) if t.elems.len() <= 13 => {
                return Ok(Ty::Tuple(t.elems.iter().map(parse).collect::<Res<_>>()?))
            }
            syn::Type::Path(syn::TypePath {
                qself: Some(q),
                path,
            }) => {
                // Concrete local projections share the alias budget. The
                // generic case needs a bound-checked impl in Parameters.
                let pair = &path.segments;
                if q.as_token.is_some()
                    && q.position != 0
                    && pair.len() == 2
                    && pair.iter().all(|p| p.arguments.is_none())
                {
                    let target = parse(&q.ty)?;
                    if let Some(name) = target
                        .data_name()
                        .filter(|_| target.generic_args().is_none())
                    {
                        let key = (pair[0].ident.to_string(), name.to_owned());
                        if let Some(associated) = self.associated.get(&key) {
                            if let Some(ty) = associated.get(&pair[1].ident.to_string()) {
                                return parse(ty);
                            }
                        }
                    }
                }
            }
            syn::Type::Path(t) if t.qself.is_none() => {
                if t.path.segments.len() == 3 && alloc_string(&t.path) {
                    return Ok(Ty::OwnedText);
                }
                if let Some(tree) = Tree::path(&t.path).filter(|_| t.path.segments.len() == 3) {
                    return tree.resolve(&t.path.segments[2].arguments, &mut parse);
                }
                if t.path.segments.len() == 3 && alloc_box(&t.path) {
                    if let syn::PathArguments::AngleBracketed(g) = &t.path.segments[2].arguments {
                        if let [syn::GenericArgument::Type(v)] =
                            g.args.iter().collect::<Vec<_>>().as_slice()
                        {
                            if matches!(v,syn::Type::Path(p) if p.path.is_ident("str")) {
                                return Ok(Ty::BoxedText);
                            }
                            if let syn::Type::Slice(s) = v {
                                let view = Ty::Slice(Box::new(parse(&s.elem)?), u32::MAX);
                                return Ok(Ty::Boxed(Box::new(view)));
                            }
                            return Ok(Ty::Boxed(Box::new(parse(v)?)));
                        }
                    }
                    return Err("alloc::boxed::Box needs exactly one pointee type".into());
                }
                if t.path.segments.len() == 3
                    && (alloc_vec(&t.path)
                        || alloc_deque(&t.path)
                        || alloc_list(&t.path)
                        || alloc_heap(&t.path))
                {
                    if let syn::PathArguments::AngleBracketed(g) = &t.path.segments[2].arguments {
                        if let [syn::GenericArgument::Type(v)] =
                            g.args.iter().collect::<Vec<_>>().as_slice()
                        {
                            let elem = Box::new(parse(v)?);
                            return Ok(if alloc_heap(&t.path) {
                                Ty::BinaryHeap(elem)
                            } else if alloc_list(&t.path) {
                                Ty::HeapList(elem)
                            } else if alloc_deque(&t.path) {
                                Ty::HeapDeque(elem)
                            } else {
                                Ty::HeapVec(elem)
                            });
                        }
                    }
                    return Err(format!(
                        "{} needs exactly one element type",
                        t.path.segments[2].ident
                    ));
                }
                if let Some(ident) = t.path.get_ident() {
                    let name = ident.to_string();
                    if let Some(alias) = self.aliases.get(&name) {
                        return parse(alias);
                    }
                    if self.parameterized.contains_key(&name) {
                        return Err(format!("type alias {name} needs concrete type arguments"));
                    }
                    if self.owner_generics(&name).is_some() {
                        return Err(format!("record {name} needs concrete type arguments"));
                    }
                    if name == "Error" && self.error_enum {
                        return Ok(Ty::Named(name));
                    }
                    return Ok(Ty::simple(&name).unwrap_or_else(|| self.record(&name)));
                }
                if t.path.segments.len() == 2
                    && t.path.segments[1].ident == "Error"
                    && t.path.segments.iter().all(|s| s.arguments.is_none())
                {
                    if t.path.segments[0].ident == "soroban_sdk" {
                        return Ok(Ty::Error);
                    }
                    if t.path.segments[0].ident == "xdr" {
                        return Ok(Ty::CodecError);
                    }
                }
                if let [syn::PathSegment {
                    ident,
                    arguments: syn::PathArguments::AngleBracketed(g),
                }] = t.path.segments.iter().collect::<Vec<_>>().as_slice()
                {
                    use syn::GenericArgument::{Const, Type};
                    let name = ident.to_string();
                    if let Some(record) = self.records.get(&name) {
                        return generic::Record::expand(record, g, self, &mut parse);
                    }
                    if let Some(template) = self.local_enums.get(&name) {
                        return generic::Sum::expand(template, g, self, &mut parse);
                    }
                    if let Some(alias) = self.parameterized.get(&name) {
                        let ty = generic::alias(alias, g, &mut parse)?;
                        return parse(&ty);
                    }
                    let args = g.args.iter().collect::<Vec<_>>();
                    return Ok(match (name.as_str(), args.as_slice()) {
                        ("Pin", [Type(v)]) => match parse(v)? {
                            Ty::Boxed(t) => Ty::Pinned(t),
                            _ => return Err("an owned Pin requires a sized Box<T>".into()),
                        },
                        ("Vec", [Type(v)]) => Ty::Vec(Box::new(parse(v)?)),
                        ("Option", [Type(v)]) => match parse(v)? {
                            t @ (Ty::Boxed(_) | Ty::Pinned(_)) => t.optional(),
                            t => Ty::Option(Box::new(t)),
                        },
                        ("Map", [Type(k), Type(v)]) => {
                            Ty::Map(Box::new(parse(k)?), Box::new(parse(v)?))
                        }
                        ("Result", [Type(k), Type(v)]) => {
                            let ok = Box::new(parse(k)?);
                            let err = parse(v)?;
                            if matches!(
                                err,
                                Ty::ParseIntError
                                    | Ty::ParseCharError
                                    | Ty::ParseBoolError
                                    | Ty::FromUtf8Error
                                    | Ty::FromUtf16Error
                                    | Ty::CodecError
                                    | Ty::ScError
                                    | Ty::ConversionError(_)
                            ) {
                                let ok = match &*ok {
                                    Ty::Named(name) if name == "usize" => Box::new(Ty::U32),
                                    Ty::Named(name) if name == "isize" => Box::new(Ty::I32),
                                    _ => ok,
                                };
                                Ty::LocalResult(ok, Box::new(err))
                            } else if matches!(&*ok, Ty::Boxed(_) | Ty::Pinned(_)) {
                                Ty::LocalResult(ok, Box::new(err))
                            } else {
                                Ty::Result(ok, Box::new(err))
                            }
                        }
                        ("BytesN", [Const(n)]) => Ty::BytesN(unsigned(n)?),
                        ("NonZero" | "Wrapping" | "Saturating", [Type(v)]) => {
                            let t = match parse(v)? {
                                Ty::Named(name) if name == "usize" => Ty::U32,
                                Ty::Named(name) if name == "isize" => Ty::I32,
                                t if t.primitive() => t,
                                _ => return Err(format!("{name} needs a Rust primitive integer")),
                            };
                            match name.as_str() {
                                "Wrapping" => Ty::Wrapping(Box::new(t)),
                                "Saturating" => Ty::Saturating(Box::new(t)),
                                _ => Ty::NonZero(Box::new(t)),
                            }
                        }
                        _ => return Err(format!("invalid type parameters for {name}")),
                    });
                }
            }
            _ => {}
        }
        Err(format!(
            "unsupported Soroban type {}",
            quote::quote!(#input)
        ))
    }
}

impl Ty {
    pub fn string_storage(&self) -> bool {
        matches!(self, Self::OwnedText | Self::BoxedText | Self::CowText)
    }

    pub fn parse_result(&self) -> Option<Ty> {
        let err = match self {
            Ty::Bool => Ty::ParseBoolError,
            Ty::Char => Ty::ParseCharError,
            Ty::OwnedText => Ty::ConversionError(ConversionKind::Infallible),
            t if t.primitive() || matches!(t, Ty::NonZero(_)) => Ty::ParseIntError,
            _ => return None,
        };
        Some(Ty::LocalResult(Box::new(self.clone()), Box::new(err)))
    }

    pub fn parse_tag(&self) -> bool {
        matches!(
            self,
            Self::ParseIntError | Self::ParseBoolError | Self::ParseCharError | Self::IntErrorKind
        )
    }

    pub fn arithmetic_wrapper(&self) -> Option<(&'static str, &Ty)> {
        match self {
            Self::Wrapping(t) => Some(("Wrapping", t)),
            Self::Saturating(t) => Some(("Saturating", t)),
            _ => None,
        }
    }

    pub fn nonzero_alias(name: &str) -> Option<(&'static str, Self)> {
        if !name.starts_with("NonZero") {
            return None;
        }
        [
            ("NonZeroU8", Self::U8),
            ("NonZeroU16", Self::U16),
            ("NonZeroU32", Self::U32),
            ("NonZeroU64", Self::U64),
            ("NonZeroU128", Self::U128),
            ("NonZeroUsize", Self::U32),
            ("NonZeroI8", Self::I8),
            ("NonZeroI16", Self::I16),
            ("NonZeroI32", Self::I32),
            ("NonZeroI64", Self::I64),
            ("NonZeroI128", Self::I128),
            ("NonZeroIsize", Self::I32),
        ]
        .into_iter()
        .find(|(id, _)| *id == name)
    }

    pub fn generic_args(&self) -> Option<&[generic::Binding]> {
        match self {
            Self::GenericRecord(r) => Some(&r.args),
            Self::GenericEnum(e) => Some(&e.args),
            _ => None,
        }
    }

    pub fn data_name(&self) -> Option<&str> {
        match self {
            Self::Named(name) | Self::LocalRecord(name) | Self::LocalEnum(name) => Some(name),
            Self::GenericRecord(record) => Some(&record.name),
            Self::GenericEnum(sum) => Some(&sum.name),
            _ => None,
        }
    }

    pub fn simple(s: &str) -> Option<Self> {
        use Ty::*;
        if let Some((_, t)) = Self::nonzero_alias(s) {
            return Some(NonZero(Box::new(t)));
        }
        Some(match s {
            "bool" => Bool,
            "char" => Char,
            "Infallible" => ConversionError(ConversionKind::Infallible),
            "ConversionError" => ConversionError(ConversionKind::Sdk),
            "TryFromIntError" => ConversionError(ConversionKind::TryFromIntError),
            "TryFromCharError" => ConversionError(ConversionKind::TryFromCharError),
            "CharTryFromError" => ConversionError(ConversionKind::CharTryFromError),
            "ParseIntError" => ParseIntError,
            "FromUtf8Error" => FromUtf8Error,
            "FromUtf16Error" => FromUtf16Error,
            "ParseCharError" => ParseCharError,
            "ParseBoolError" => ParseBoolError,
            "IntErrorKind" => IntErrorKind,
            "Val" => Val,
            "Error" => Error,
            "Void" => Void,
            "u8" => U8,
            "i8" => I8,
            "u16" => U16,
            "i16" => I16,
            "u32" => U32,
            "i32" => I32,
            "u64" => U64,
            "i64" => I64,
            "u128" => U128,
            "i128" => I128,
            "U256" | "u256" => U256,
            "I256" | "i256" => I256,
            "Timepoint" => Timepoint,
            "Duration" => Duration,
            "Address" => Address,
            "MuxedAddress" => MuxedAddress,
            "Bytes" => Bytes,
            "String" => String,
            "Symbol" => Symbol,
            _ => Curve(Wrapper::parse(s)?),
        })
    }

    pub fn xdr(&self) -> D {
        use Ty::*;
        match self {
            Void => D::Void,
            Bool => D::Bool,
            Val => D::Val,
            Error => D::Error,
            Curve(kind) => kind.wire().xdr(),
            Array(..) | Slice(..) | HeapVec(_) | HeapDeque(_) | HeapList(_) | BinaryHeap(_)
            | BytesBuffer(_) => {
                unreachable!("local array in contract spec")
            }
            Boxed(_) | Pinned(_) | AnyBox(..) => unreachable!("local Box in contract spec"),
            HeapMap(..) | HeapSet(_) => unreachable!("local ordered collection in contract spec"),
            NonZero(_) | Wrapping(_) | Saturating(_) => unreachable!("local word in contract spec"),
            U8 | I8 | U16 | I16 => unreachable!("narrow Rust integer in contract spec"),
            U32 => D::U32,
            I32 => D::I32,
            U64 => D::U64,
            I64 => D::I64,
            U128 => D::U128,
            I128 => D::I128,
            U256 => D::U256,
            I256 => D::I256,
            Timepoint => D::Timepoint,
            Duration => D::Duration,
            Char | Surrogate | Text(_) | OwnedText | BoxedText | CowText | FromUtf8Error
            | FromUtf16Error | Utf8Chunk(_) | Utf8Error => {
                unreachable!("UTF-8 view in public interface")
            }
            AddressPayload => unreachable!("address payload in public interface"),
            Address => D::Address,
            MuxedAddress => D::MuxedAddress,
            Bytes => D::Bytes,
            String => D::String,
            Symbol => D::Symbol,
            BytesN(n) => D::BytesN(x::ScSpecTypeBytesN { n: *n }),
            Vec(t) => D::Vec(Box::new(x::ScSpecTypeVec {
                element_type: Box::new(t.xdr()),
            })),
            Option(t) => D::Option(Box::new(x::ScSpecTypeOption {
                value_type: Box::new(t.xdr()),
            })),
            Map(k, v) => D::Map(Box::new(x::ScSpecTypeMap {
                key_type: Box::new(k.xdr()),
                value_type: Box::new(v.xdr()),
            })),
            ParseIntError | ParseBoolError | ParseCharError | IntErrorKind | Ordering
            | DisjointError | OpaqueError | ConversionError(_) | InvokeError | ScError
            | CodecError | LocalResult(..) | LocalOption(_) | LocalRecord(_) | LocalEnum(_)
            | GenericEnum(_) | GenericRecord(_) | SolStruct(_) | SolBytes32 | SolUint256 => {
                unreachable!("local result in public interface")
            }
            Result(k, v) => D::Result(Box::new(x::ScSpecTypeResult {
                ok_type: Box::new(k.xdr()),
                error_type: Box::new(v.xdr()),
            })),
            Tuple(items) => D::Tuple(Box::new(x::ScSpecTypeTuple {
                value_types: items
                    .iter()
                    .map(Self::xdr)
                    .collect::<std::vec::Vec<_>>()
                    .try_into()
                    .unwrap(),
            })),
            Named(name) => D::Udt(x::ScSpecTypeUdt {
                name: name.as_str().try_into().unwrap(),
            }),
        }
    }

    pub fn primitive(&self) -> bool {
        matches!(
            self,
            Self::U8
                | Self::I8
                | Self::U16
                | Self::I16
                | Self::U32
                | Self::I32
                | Self::U64
                | Self::I64
                | Self::U128
                | Self::I128
        )
    }

    pub fn integer(&self) -> Option<(u32, bool)> {
        use Ty::*;
        Some(match self {
            U8 => (8, false),
            I8 => (8, true),
            U16 => (16, false),
            I16 => (16, true),
            U32 => (32, false),
            I32 | Ordering | DisjointError => (32, true),
            U64 | Timepoint | Duration => (64, false),
            I64 => (64, true),
            U128 => (128, false),
            I128 => (128, true),
            U256 => (256, false),
            I256 => (256, true),
            _ => return None,
        })
    }

    pub fn bounds(&self) -> (String, String) {
        let (bits, signed) = self.integer().unwrap();
        let max = ethnum::U256::MAX >> (256 - bits + u32::from(signed));
        (
            if signed {
                format!("-{}", max + 1)
            } else {
                "0".into()
            },
            max.to_string(),
        )
    }

    /// The immediate tag for a scalar, or the sole tag for an object.
    /// Sum types and opaque Val values need a structural check instead.
    pub fn tag(&self) -> Option<i64> {
        use soroban_env_common::Tag;
        use Ty::*;
        Some(match self {
            Bool => Tag::False,
            Void | OpaqueError | ConversionError(_) => Tag::Void,
            Error | InvokeError | ScError => Tag::Error,
            Curve(kind) => return kind.wire().tag(),
            Boxed(t) | Pinned(t) | AnyBox(t, _) | NonZero(t) | Wrapping(t) | Saturating(t) => {
                return t.tag()
            }
            Char | Surrogate | U8 | U16 | U32 | ParseIntError | ParseBoolError | ParseCharError
            | IntErrorKind | CodecError => Tag::U32Val,
            I8 | I16 | I32 | Ordering | DisjointError => Tag::I32Val,
            U64 => Tag::U64Small,
            I64 => Tag::I64Small,
            Timepoint => Tag::TimepointSmall,
            Duration => Tag::DurationSmall,
            U128 => Tag::U128Small,
            I128 => Tag::I128Small,
            U256 => Tag::U256Small,
            I256 => Tag::I256Small,
            Symbol => Tag::SymbolSmall,
            Array(t, _) | Slice(t, _) | HeapVec(t) | HeapDeque(t) | HeapList(t) | BinaryHeap(t)
                if **t == U8 =>
            {
                Tag::BytesObject
            }
            Array(..) | Slice(..) | HeapVec(_) | HeapDeque(_) | HeapList(_) | BinaryHeap(_) => {
                Tag::VecObject
            }
            OwnedText | BoxedText | CowText | Text(_) | Bytes | BytesN(_) | BytesBuffer(_) => {
                Tag::BytesObject
            }
            FromUtf8Error => Tag::VecObject,
            FromUtf16Error => Tag::Void,
            Utf8Chunk(_) | Utf8Error => Tag::VecObject,
            String => Tag::StringObject,
            Vec(_) | Tuple(_) | LocalResult(..) | LocalOption(_) => Tag::VecObject,
            Map(_, _) | HeapMap(..) | HeapSet(_) => Tag::MapObject,
            AddressPayload | SolStruct(_) | SolBytes32 | SolUint256 => Tag::BytesObject,
            Address => Tag::AddressObject,
            MuxedAddress => Tag::MuxedAddressObject,
            GenericEnum(sum) if sum.layout.scalar => Tag::U32Val,
            GenericEnum(_) => Tag::VecObject,
            Val | Option(_) | Result(..) | Named(_) | LocalRecord(_) | LocalEnum(_)
            | GenericRecord(_) => return None,
        } as i64)
    }

    pub fn pointer_word(&self) -> Option<Ty> {
        match self {
            Self::Named(name) if name == "usize" => Some(Self::U32),
            Self::Named(name) if name == "isize" => Some(Self::I32),
            _ => None,
        }
    }

    pub fn local_primitive(name: &str) -> Option<Ty> {
        match name {
            "usize" => Some(Ty::U32),
            "isize" => Some(Ty::I32),
            _ => Self::simple(name),
        }
    }

    // An SDK collection stores one serialized word per member. A
    // Rust byte array is backed by a Bytes object and decoded lazily.
    // The public spec checker separately enforces require_abi_width.
    pub fn sdk_member(&self) -> Res<()> {
        // A nested SDK object retains its own element conversions. Check
        // both sides of a Map, without changing the logical types or
        // making a read of the outer object decode the inner elements.
        match self {
            Self::Tuple(fields) => fields.iter().try_for_each(Self::sdk_member),
            // env-common forwards Option to its payload and Result to
            // its Ok codec. Neither relaxes the Result error channel.
            Self::Vec(t) | Self::Option(t) => t.sdk_member(),
            Self::Result(t, e) => {
                t.sdk_member()?;
                e.require_abi_width()
            }
            Self::Map(k, v) => {
                k.sdk_member()?;
                v.sdk_member()
            }
            _ => match self.fixed_bytes() {
                Some(wire) => wire.require_abi_width(),
                None => self.require_abi_width(),
            },
        }
    }

    pub fn wire_safe(&self) -> Res<()> {
        match self {
            Self::Vec(_) | Self::Map(..) => self.sdk_member()?,
            _ => self.require_abi_width()?,
        }
        self.general_value()
    }

    // SDK 30.1 SpecTypeDef checks these two discriminants recursively.
    // A Val may deliberately hold either tag, and a UDT has its own spec
    // name. Neither counts as a static collision in the SDK.
    pub fn spec_shape(&self, sdk: bool) -> Res<()> {
        fn can_be_void(t: &Ty) -> bool {
            match t {
                Ty::Void | Ty::Option(_) => true,
                Ty::Result(ok, _) => can_be_void(ok),
                _ => false,
            }
        }
        fn can_be_error(t: &Ty) -> bool {
            match t {
                Ty::Error | Ty::Result(..) => true,
                Ty::Option(some) => can_be_error(some),
                _ => false,
            }
        }
        match self {
            Self::Option(t) if sdk && can_be_void(t) => {
                Err("SDK Option payload can be Void and is indistinguishable from None".into())
            }
            Self::Result(t, _) if sdk && can_be_error(t) => {
                Err("SDK Result Ok payload can be Error and is indistinguishable from Err".into())
            }
            Self::Option(t) | Self::Vec(t) => t.spec_shape(sdk),
            Self::Map(k, v) | Self::Result(k, v) => {
                k.spec_shape(sdk)?;
                v.spec_shape(sdk)
            }
            // env-common implements conversions for tuples of up to 13
            // items. ScSpecTypeTuple.value_types can describe only 12.
            Self::Tuple(fields) if fields.len() > 12 => {
                Err("Soroban interface tuples hold at most 12 fields. Keep the 13-tuple local or export a contract type".into())
            }
            Self::Tuple(fields) => fields.iter().try_for_each(|t| t.spec_shape(sdk)),
            _ => Ok(()),
        }
    }

    pub fn require_abi_width(&self) -> Res<()> {
        match self {
            Self::FromUtf8Error | Self::FromUtf16Error => Err("owned string conversion errors are local. Match the error before returning".into()),
            t if t.string_storage() => Err("alloc::string::String is local. Use soroban_sdk::String or Bytes at the Soroban ABI".into()),
            Self::ScError | Self::CodecError => Err("convert local XDR errors to an SDK Error or Val before crossing the Soroban ABI".into()),
            Self::ConversionError(_) => Err("Rust conversion errors are local. Match the error before crossing the Soroban ABI".into()),
            Self::NonZero(_) => Err("NonZero is local. Use get() to export its primitive value".into()),
            t if t.parse_tag() => Err("parse errors and their kinds are local. Match them before returning".into()),
            Self::Wrapping(_) | Self::Saturating(_) => Err("Wrapping and Saturating are local. Export the primitive .0 field".into()),
            Self::LocalResult(ok, _) if matches!(**ok, Self::NonZero(_)) => {
                Err("match on the local Result before crossing the Soroban ABI".into())
            }
            Self::LocalOption(_) | Self::LocalResult(..) => self.general_value(),
            Self::GenericRecord(record) => Err(format!(
                "generic record {} is local. Use a concrete #[contracttype] at the Soroban ABI", record.name
            )),
            Self::LocalRecord(name) => Err(format!(
                "plain Rust struct {name} is local. Add #[contracttype] to use it in the Soroban ABI"
            )),
            Self::LocalEnum(name) => Err(format!(
                "plain Rust enum {name} is local. Use a #[contracttype] for the Soroban ABI"
            )),
            Self::GenericEnum(sum) => Err(format!(
                "generic enum {} is local. Use a concrete #[contracttype] for the Soroban ABI", sum.name
            )),
            Self::SolStruct(_) | Self::SolBytes32 | Self::SolUint256 => Err(
                "encode a sol! value as SDK Bytes before crossing the Soroban ABI".into()
            ),
            Self::Surrogate => Err("decode errors are local. Export the surrogate as u32".into()),
            Self::Char=>Err("char is local. Export a u32 scalar value instead".into()),
            Self::Text(_)|Self::Utf8Chunk(_)|Self::Utf8Error=>Err("UTF-8 slices and chunks are local. Convert to SDK String or Bytes first".into()),
            Self::AddressPayload=>Err("AddressPayload is local. Convert to Address or extract the 32-byte payload first".into()),
            Self::Boxed(_) => Err("alloc::boxed::Box is local. Export the pointee at the Soroban ABI".into()),
            Self::Pinned(_) => Err("Pin<Box<T>> is local. Export the pointee at the Soroban ABI".into()),
            Self::AnyBox(..) => Err("a Box<dyn Any> cannot cross the Soroban ABI".into()),
            Self::HeapVec(_) => Err("alloc::vec::Vec is local. Use soroban_sdk::Vec or Bytes at the Soroban ABI".into()),
            Self::HeapDeque(_) => Err("VecDeque is local. Use SDK types at the Soroban ABI".into()),
            Self::HeapList(_) => Err("LinkedList is local. Use SDK types at the Soroban ABI".into()),
            Self::BinaryHeap(_) => Err("BinaryHeap is local. Use SDK types at the Soroban ABI".into()),
            Self::HeapMap(..) | Self::HeapSet(_) => Err("BTreeMap and BTreeSet are local. Use SDK types at the Soroban ABI".into()),
            Self::DisjointError => Err("GetDisjointMutError is local. Match it before returning".into()),
            Self::BytesBuffer(_) => Err("BytesBuffer is local. Convert its as_slice() view to SDK Bytes first".into()),
            Self::Ordering => Err("Ordering is a local comparison result. Return an integer or a boolean".into()),
            Self::Array(..) | Self::Slice(..) => Err("fixed arrays are local Rust values. Use BytesN or Vec at the Soroban ABI".into()),
            Self::U8 | Self::I8 | Self::U16 | Self::I16 => Err(
                "8- and 16-bit integers are local Rust values. Cast to i32 or u32 before crossing the Soroban ABI".into()
            ),
            Self::Tuple(parts) => parts.iter().try_for_each(Self::require_abi_width),
            Self::Map(a, b) | Self::Result(a, b) => {
                a.require_abi_width()?;
                b.require_abi_width()
            }
            Self::Vec(t) | Self::Option(t) => t.require_abi_width(),
            _ => Ok(()),
        }
    }

    // SDK conversions for local byte arrays use a Bytes object of
    // the declared width. A spec still requires an explicit wire type.
    pub fn fixed_bytes(&self) -> Option<Self> {
        match self.array() {
            Some((Self::U8, n)) => Some(Self::BytesN(n)),
            _ => None,
        }
    }

    // Option preserves the SDK's Void sentinel. An empty byte object
    // is always Some, even at width zero.
    pub fn byte_carrier(&self) -> Option<Self> {
        match self {
            Self::Option(t) => t.fixed_bytes().map(|ty| Self::Option(Box::new(ty))),
            other => other.fixed_bytes(),
        }
    }

    // A standalone client and a raw Env invocation use local Rust
    // codecs. Inside tuples and SDK containers, fixed byte arrays
    // have exactly the SDK BytesN representation. Preserve the error
    // arm of Result. The wire shape checker still validates it.
    pub fn client_bytes(&self) -> Option<Self> {
        fn carrier(ty: &Ty) -> Ty {
            match ty {
                Ty::Option(t) => Ty::Option(Box::new(carrier(t))),
                Ty::Result(t, e) => Ty::Result(Box::new(carrier(t)), e.clone()),
                Ty::Vec(t) => Ty::Vec(Box::new(carrier(t))),
                Ty::Map(k, v) => Ty::Map(Box::new(carrier(k)), Box::new(carrier(v))),
                Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(carrier).collect()),
                _ => ty.fixed_bytes().unwrap_or_else(|| ty.clone()),
            }
        }
        let wire = carrier(self);
        (wire != *self).then_some(wire)
    }

    pub fn array(&self) -> Option<(&Ty, u32)> {
        match self {
            Self::Array(t, n) => Some((t, *n)),
            _ => None,
        }
    }

    // Internal storage is sequential even for Rust collections that
    // intentionally do not expose indexing or contiguous slice borrows.
    pub fn sequence_storage(&self) -> Option<(&Ty, u32)> {
        match self {
            Self::HeapList(t) | Self::BinaryHeap(t) => Some((t, u32::MAX)),
            _ => self.sequence(),
        }
    }

    pub fn sequence(&self) -> Option<(&Ty, u32)> {
        match self {
            Self::Slice(t, n) => Some((t, *n)),
            Self::HeapVec(t) | Self::HeapDeque(t) => Some((t, u32::MAX)),
            _ => self.array(),
        }
    }

    pub fn general_value(&self) -> Res<()> {
        if self.local_result() {
            return Err(
                "handle the local SDK result before passing it across the contract boundary".into(),
            );
        }
        Ok(())
    }

    fn local_result(&self) -> bool {
        match self {
            Self::LocalResult(..)
            | Self::LocalOption(_)
            | Self::InvokeError
            | Self::ScError
            | Self::CodecError
            | Self::ConversionError(_)
            | Self::OpaqueError => true,
            Self::Tuple(parts) => parts.iter().any(Self::local_result),
            Self::Map(a, b) | Self::HeapMap(a, b) | Self::Result(a, b) => {
                a.local_result() || b.local_result()
            }
            Self::Boxed(k) | Self::Pinned(k) | Self::AnyBox(k, _) | Self::HeapSet(k) => {
                k.local_result()
            }
            Self::Array(t, _)
            | Self::Slice(t, _)
            | Self::HeapVec(t)
            | Self::HeapDeque(t)
            | Self::HeapList(t)
            | Self::BinaryHeap(t)
            | Self::Vec(t)
            | Self::Option(t) => t.local_result(),
            _ => false,
        }
    }

    // Error types accepted by env-common's TryFromVal / TryIntoVal.
    // ScError and xdr::Error are guest-only, never contract ABI types.
    pub(super) fn sdk_conversion_error(&self, defs: &Defs) -> bool {
        matches!(
            self,
            Self::ConversionError(ConversionKind::Sdk | ConversionKind::Infallible)
                | Self::CodecError
                | Self::ScError
        ) || self.contract_error(defs)
    }

    pub(super) fn contract_error(&self, defs: &Defs) -> bool {
        *self == Self::Error
            || matches!(self, Self::Named(n) if matches!(defs.types.get(n),Some(Data::Enum(_,true))))
    }

    pub fn optional(self) -> Self {
        // A Val can be Void, including the value of an existing storage
        // entry or collection item. Keep an independent discriminant for
        // local presence even when the payload itself is the wire sentinel.
        let ambiguous = self.tag() == Self::Void.tag()
            || matches!(
                self,
                Self::Val
                    | Self::Option(_)
                    | Self::LocalOption(_)
                    | Self::Boxed(_)
                    | Self::Pinned(_)
                    | Self::AnyBox(..)
            )
            || matches!(&self,Self::Result(ok,_) if ok.tag()==Self::Void.tag() || matches!(&**ok,Self::Option(_) | Self::Val));
        if ambiguous {
            Self::LocalOption(Box::new(self))
        } else {
            Self::Option(Box::new(self))
        }
    }

    pub fn outcome(self, err: Option<&Ty>, defs: &Defs) -> Self {
        match err {
            None => self.optional(),
            Some(e)
                if self.contract_error(defs)
                    // Some(Err(code)) is still a successful lookup. Its
                    // wire payload alone looks like the outer error.
                    || matches!(&self, Self::Option(t)
                        if t.contract_error(defs) || matches!(**t, Self::Result(..)))
                    || matches!(
                        self,
                        Self::Val
                            | Self::Result(..)
                            | Self::LocalResult(..)
                            | Self::Boxed(_)
                            | Self::Pinned(_)
                            | Self::AnyBox(..)
                    )
                    || !e.contract_error(defs) =>
            {
                Self::LocalResult(Box::new(self), Box::new(e.clone()))
            }
            Some(e) => Self::Result(Box::new(self), Box::new(e.clone())),
        }
    }

    // Use local, discriminated carriers only for Rust intermediates. The
    // public ABI, record fields and storage still use the SDK wire types.
    pub fn local(self, defs: &Defs) -> Self {
        match self {
            Self::Named(n) if defs.tagged_record(&n) => Self::LocalRecord(n),
            Self::Named(n) if n == "InvokeError" && !defs.types.contains_key(&n) => {
                Self::InvokeError
            }
            // Rust arrays retain element tags just like Rust tuples.
            // SDK Vec and Map own serialized elements and stay opaque.
            Self::Array(t, n) if !defs.contracts.is_empty() => {
                Self::Array(Box::new(t.local(defs)), n)
            }
            Self::Boxed(t) => Self::Boxed(Box::new(t.local(defs))),
            Self::Pinned(t) => Self::Pinned(Box::new(t.local(defs))),
            Self::HeapMap(k, v) => Self::HeapMap(k, Box::new(v.local(defs))),
            Self::Option(t) => t.local(defs).optional(),
            Self::Result(ok, err) => ok.local(defs).outcome(Some(&err.local(defs)), defs),
            Self::Tuple(ts) => Self::Tuple(ts.into_iter().map(|t| t.local(defs)).collect()),
            other => other.pointer_word().unwrap_or(other),
        }
    }

    pub fn valid(&self, defs: &Defs) -> Res<()> {
        match self {
            Self::GenericRecord(record) => record.valid(defs),
            Self::GenericEnum(sum) => sum.valid(defs),
            Self::Named(key) if !defs.types.contains_key(key) => {
                Err(format!("unknown Soroban type {key}"))
            }
            Self::Tuple(items) => items.iter().try_for_each(|t| t.valid(defs)),
            Self::HeapMap(k, v) => {
                k.valid(defs)?;
                k.tree_key()?;
                v.valid(defs)
            }
            Self::HeapSet(k) => {
                k.valid(defs)?;
                k.tree_key()
            }
            Self::Map(k, v) | Self::LocalResult(k, v) => {
                k.valid(defs)?;
                v.valid(defs)
            }
            Self::Result(t, e) => {
                if !e.contract_error(defs) {
                    return Err("Result needs a contract error type".into());
                }
                t.valid(defs)
            }
            Self::Option(v) if matches!(**v, Self::Void | Self::Option(_)) => {
                Err("an optional value must be distinguishable from Void".into())
            }
            Self::Array(v, _)
            | Self::Slice(v, _)
            | Self::Boxed(v)
            | Self::Pinned(v)
            | Self::AnyBox(v, _)
            | Self::HeapVec(v)
            | Self::HeapDeque(v)
            | Self::HeapList(v)
            | Self::BinaryHeap(v)
            | Self::Option(v)
            | Self::LocalOption(v)
            | Self::Vec(v) => v.valid(defs),
            _ => Ok(()),
        }
    }
}

pub fn unsigned(ex: &syn::Expr) -> Res<u32> {
    if let syn::Expr::Block(b) = ex {
        if let [syn::Stmt::Expr(inner, None)] = b.block.stmts.as_slice() {
            return unsigned(inner);
        }
    }
    if let syn::Expr::Lit(syn::ExprLit {
        lit: syn::Lit::Int(v),
        ..
    }) = ex
    {
        if let Ok(n) = v.base10_parse() {
            return Ok(n);
        }
    }
    Err("expected an unsigned 32-bit literal".into())
}

/// Numeric constants are normalized before being put in the instruction stream.
pub fn number(ty: &Ty, s: &str) -> Res<String> {
    let bad = || format!("{s} is outside the range of {ty:?}");
    let (bits, signed) = ty.integer().ok_or_else(bad)?;
    if signed {
        let n = s.parse::<ethnum::I256>().map_err(|_| bad())?;
        if (n << (256 - bits)) >> (256 - bits) != n {
            return Err(bad());
        }
        Ok(n.to_string())
    } else {
        let n = s.parse::<ethnum::U256>().map_err(|_| bad())?;
        if n > ethnum::U256::MAX >> (256 - bits) {
            return Err(bad());
        }
        Ok(n.to_string())
    }
}

pub fn symbol(s: &str) -> Res<()> {
    if s.len() > 32 || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return Err(format!(
            "invalid Symbol {s:?}, use up to 32 ASCII letters, digits or underscores"
        ));
    }
    Ok(())
}

pub fn name(s: &str, limit: usize) -> Res<()> {
    if s.len() > limit || s.is_empty() || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(format!("expected a name of at most {limit} bytes"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/internal/types.rs"]
mod type_tests;
