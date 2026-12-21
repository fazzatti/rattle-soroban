//! Reject every incompatible argument tag, using the Rust specification
//! as the authority. Test small and object encodings of wide values, both
//! address forms and lengths on either side of a fixed byte array.
use soroban_sdk::xdr::{
    AccountId, ContractId, Duration, Hash, Int128Parts, Int256Parts, MuxedEd25519Account,
    PublicKey, ScAddress, ScError, ScSpecEntry as Entry, ScSpecTypeDef as Type, ScVal as V,
    TimePoint, UInt128Parts, UInt256Parts, Uint256,
};

fn can_decode(spec: &[Entry], ty: &Type, value: &V) -> bool {
    match ty {
        Type::Val => true,
        Type::Bool => matches!(value, V::Bool(_)),
        Type::Void => matches!(value, V::Void),
        Type::Error => matches!(value, V::Error(_)),
        Type::U32 => matches!(value, V::U32(_)),
        Type::I32 => matches!(value, V::I32(_)),
        Type::U64 => matches!(value, V::U64(_)),
        Type::I64 => matches!(value, V::I64(_)),
        Type::Timepoint => matches!(value, V::Timepoint(_)),
        Type::Duration => matches!(value, V::Duration(_)),
        Type::U128 => matches!(value, V::U128(_)),
        Type::I128 => matches!(value, V::I128(_)),
        Type::U256 => matches!(value, V::U256(_)),
        Type::I256 => matches!(value, V::I256(_)),
        Type::Bytes => matches!(value, V::Bytes(_)),
        Type::BytesN(n) => matches!(value, V::Bytes(b) if b.0.len() == n.n as usize),
        Type::String => matches!(value, V::String(_)),
        Type::Symbol => matches!(value, V::Symbol(_)),
        Type::Address => matches!(
            value,
            V::Address(ScAddress::Account(_) | ScAddress::Contract(_))
        ),
        Type::MuxedAddress => matches!(value, V::Address(_)),
        Type::Map(_) => matches!(value, V::Map(_)),
        Type::Vec(_) | Type::Tuple(_) => matches!(value, V::Vec(_)),
        Type::Option(inner) => {
            matches!(value, V::Void) || can_decode(spec, &inner.value_type, value)
        }
        Type::Result(inner) => {
            can_decode(spec, &inner.ok_type, value) || can_decode(spec, &inner.error_type, value)
        }
        Type::Udt(t) => spec
            .iter()
            .find_map(|entry| match entry {
                Entry::UdtEnumV0(e) if e.name == t.name => Some(matches!(value, V::U32(_))),
                Entry::UdtErrorEnumV0(e) if e.name == t.name => Some(matches!(value, V::Error(_))),
                Entry::UdtUnionV0(e) if e.name == t.name => Some(matches!(value, V::Vec(_))),
                Entry::UdtStructV0(s) if s.name == t.name => {
                    let tuple = s.fields.first().is_some_and(|f| f.name.as_slice() == b"0");
                    Some(if tuple {
                        matches!(value, V::Vec(_))
                    } else {
                        matches!(value, V::Map(_))
                    })
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no guest type for {t:?}")),
    }
}

pub(super) fn incompatible(spec: &[Entry], ty: &Type) -> Vec<V> {
    let mut samples = vec![
        V::I64(7),
        V::I64(i64::MIN),
        V::U64(7),
        V::U64(u64::MAX),
        V::Bool(false),
        V::Bool(true),
        V::Void,
        V::Error(ScError::Contract(17)),
        V::I32(-1),
        V::U32(u32::MAX),
        V::Timepoint(TimePoint(1)),
        V::Timepoint(TimePoint(u64::MAX)),
        V::Duration(Duration(1)),
        V::Duration(Duration(u64::MAX)),
        V::I128(Default::default()),
        V::I128(Int128Parts {
            hi: i64::MIN,
            lo: 0,
        }),
        V::U128(Default::default()),
        V::U128(UInt128Parts {
            hi: u64::MAX,
            lo: u64::MAX,
        }),
        V::I256(Default::default()),
        V::I256(Int256Parts {
            hi_hi: -1,
            ..Default::default()
        }),
        V::U256(Default::default()),
        V::U256(UInt256Parts {
            hi_hi: 1,
            ..Default::default()
        }),
        V::Bytes(Default::default()),
        V::String(Default::default()),
        V::Symbol(Default::default()),
        V::Symbol("long_symbol".try_into().unwrap()),
        V::Vec(Some(Default::default())),
        V::Map(Some(Default::default())),
        V::Address(ScAddress::Account(AccountId(
            PublicKey::PublicKeyTypeEd25519(Uint256([43; 32])),
        ))),
        V::Address(ScAddress::Contract(ContractId(Hash([44; 32])))),
        V::Address(ScAddress::MuxedAccount(MuxedEd25519Account {
            id: 8,
            ed25519: Uint256([43; 32]),
        })),
    ];
    let mut base = ty;
    while let Type::Option(inner) = base {
        base = &inner.value_type;
    }
    if let Type::BytesN(n) = base {
        if n.n <= 512 {
            let len = n.n as usize;
            if len > 1 {
                samples.push(V::Bytes(vec![0; len - 1].try_into().unwrap()));
            }
            samples.push(V::Bytes(vec![0; len + 1].try_into().unwrap()));
        }
    }
    samples.retain(|value| !can_decode(spec, ty, value));
    samples
}
