//! Source types and their standard Soroban interface descriptions.
use super::*;
use stellar_xdr::{self as x, ScSpecTypeDef as D};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ty {
    Void,
    Bool,
    Val,
    Error,
    // An unrecognized contract error or host abort, only inside a try_call.
    InvokeError,
    Curve(Wrapper),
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
    MuxedAddress,
    Bytes,
    BytesN(u32),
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
    Named(String),
}

#[derive(Default)]
pub(super) struct Names {
    pub aliases: BTreeMap<String, syn::Type>,
    pub error_enum: bool,
}

impl Names {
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
            syn::Type::Tuple(t) if t.elems.is_empty() => return Ok(Ty::Void),
            syn::Type::Tuple(t) if t.elems.len() <= 12 => {
                return Ok(Ty::Tuple(t.elems.iter().map(parse).collect::<Res<_>>()?))
            }
            syn::Type::Path(t) if t.qself.is_none() => {
                if let Some(ident) = t.path.get_ident() {
                    let name = ident.to_string();
                    if let Some(alias) = self.aliases.get(&name) {
                        return parse(alias);
                    }
                    if name == "Error" && self.error_enum {
                        return Ok(Ty::Named(name));
                    }
                    return Ok(Ty::simple(&name).unwrap_or(Ty::Named(name)));
                }
                if t.path.segments.len() == 2
                    && t.path.segments[0].ident == "soroban_sdk"
                    && t.path.segments[1].ident == "Error"
                    && t.path.segments.iter().all(|s| s.arguments.is_none())
                {
                    return Ok(Ty::Error);
                }
                if let [syn::PathSegment {
                    ident,
                    arguments: syn::PathArguments::AngleBracketed(g),
                }] = t.path.segments.iter().collect::<Vec<_>>().as_slice()
                {
                    use syn::GenericArgument::{Const, Type};
                    let name = ident.to_string();
                    let args = g.args.iter().collect::<Vec<_>>();
                    return Ok(match (name.as_str(), args.as_slice()) {
                        ("Vec", [Type(v)]) => Ty::Vec(Box::new(parse(v)?)),
                        ("Option", [Type(v)]) => Ty::Option(Box::new(parse(v)?)),
                        ("Map", [Type(k), Type(v)]) => {
                            Ty::Map(Box::new(parse(k)?), Box::new(parse(v)?))
                        }
                        ("Result", [Type(k), Type(v)]) => {
                            Ty::Result(Box::new(parse(k)?), Box::new(parse(v)?))
                        }
                        ("BytesN", [Const(n)]) => Ty::BytesN(unsigned(n)?),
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
    pub fn simple(s: &str) -> Option<Self> {
        use Ty::*;
        Some(match s {
            "bool" => Bool,
            "Val" => Val,
            "Error" => Error,
            "Void" => Void,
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
            // The SDK checks point widths on decode and defers validation
            // to the consuming host function. Scalars and field elements
            // instead require the validating local constructors.
            "Bls12381G1Affine" | "Bls12381G2Affine" | "Bn254G1Affine" | "Bn254G2Affine" => {
                Curve(Wrapper::parse(s).unwrap())
            }
            _ => return None,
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
            InvokeError | LocalResult(..) => unreachable!("local result in public interface"),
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
            Self::U32 | Self::I32 | Self::U64 | Self::I64 | Self::U128 | Self::I128
        )
    }

    pub fn integer(&self) -> Option<(u32, bool)> {
        use Ty::*;
        Some(match self {
            U32 => (32, false),
            I32 => (32, true),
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
            Void => Tag::Void,
            Error | InvokeError => Tag::Error,
            Curve(kind) => return kind.wire().tag(),
            U32 => Tag::U32Val,
            I32 => Tag::I32Val,
            U64 => Tag::U64Small,
            I64 => Tag::I64Small,
            Timepoint => Tag::TimepointSmall,
            Duration => Tag::DurationSmall,
            U128 => Tag::U128Small,
            I128 => Tag::I128Small,
            U256 => Tag::U256Small,
            I256 => Tag::I256Small,
            Symbol => Tag::SymbolSmall,
            Bytes | BytesN(_) => Tag::BytesObject,
            String => Tag::StringObject,
            Vec(_) | Tuple(_) | LocalResult(..) => Tag::VecObject,
            Map(_, _) => Tag::MapObject,
            Address => Tag::AddressObject,
            MuxedAddress => Tag::MuxedAddressObject,
            Val | Option(_) | Result(..) | Named(_) => return None,
        } as i64)
    }

    pub fn wire_safe(&self) -> Res<()> {
        if self.local_result() {
            return Err(
                "handle the local SDK result before passing it across the contract boundary".into(),
            );
        }
        Ok(())
    }

    fn local_result(&self) -> bool {
        match self {
            Self::LocalResult(..) | Self::InvokeError => true,
            Self::Tuple(parts) => parts.iter().any(Self::local_result),
            Self::Map(a, b) | Self::Result(a, b) => a.local_result() || b.local_result(),
            Self::Vec(t) | Self::Option(t) => t.local_result(),
            _ => false,
        }
    }

    pub fn valid(&self, defs: &Defs) -> Res<()> {
        match self {
            Self::Named(key) if !defs.types.contains_key(key) => {
                Err(format!("unknown Soroban type {key}"))
            }
            Self::Tuple(items) => items.iter().try_for_each(|t| t.valid(defs)),
            Self::Map(k, v) => {
                k.valid(defs)?;
                v.valid(defs)
            }
            Self::Result(t, e) => {
                if **e != Self::Error
                    && !matches!(&**e, Self::Named(n) if matches!(defs.types.get(n),Some(Data::Enum(_,true))))
                {
                    return Err("Result needs a contract error type".into());
                }
                t.valid(defs)
            }
            Self::Option(v) if matches!(**v, Self::Void | Self::Option(_)) => {
                Err("an optional value must be distinguishable from Void".into())
            }
            Self::Option(v) | Self::Vec(v) => v.valid(defs),
            _ => Ok(()),
        }
    }
}

pub fn unsigned(ex: &syn::Expr) -> Res<u32> {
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
