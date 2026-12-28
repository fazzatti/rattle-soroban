#![no_std]
use soroban_sdk::xdr::{
    self,
    int128_helpers::{i128_from_pieces, i128_hi, i128_lo},
    Discriminant, Enum, Int128Parts, Name, ScError, ScErrorCode, ScErrorType, ScNonceKey, ScVal,
    ScValType, Union, Validate, Variants, VERSION, XDR_FILES_SHA256,
};
use soroban_sdk::{
    contract, contractimpl,
    xdr::{FromXdr, ToXdr},
    Bytes, Env, Error, String, Val, I256, U256,
};

type Group = (u32, u32, u32, u32, u32, u32);
type Limits = (Group, Group, Group);
type Constants = (
    (u32, u32),
    (u64, u64, u64),
    (u64, u64, u64, u64),
    (u64, u64, u64),
);

fn enum_count<T: Enum + 'static>() -> u32 {
    <T as Variants<T>>::variants().count() as u32
}

fn values<T: Union<ScValType>>() -> u32 {
    T::variants().count() as u32
}

#[contract]
pub struct XdrParts;

#[contractimpl]
impl XdrParts {
    pub fn constants() -> Constants {
        (
            (I256::BITS, U256::BITS),
            (
                Val::I32_ZERO.to_val().get_payload(),
                Val::I32_MIN.to_val().get_payload(),
                Val::I32_MAX.to_val().get_payload(),
            ),
            (
                Val::U32_ZERO.to_val().get_payload(),
                Val::U32_ONE.to_val().get_payload(),
                Val::U32_MIN.to_val().get_payload(),
                Val::U32_MAX.to_val().get_payload(),
            ),
            (
                Val::VOID.to_val().get_payload(),
                Val::TRUE.to_val().get_payload(),
                Val::FALSE.to_val().get_payload(),
            ),
        )
    }

    pub fn signed(n: i128, hi: i64, lo: u64) -> (i64, u64, i128) {
        (i128_hi(n), i128_lo(n), i128_from_pieces(hi, lo))
    }

    pub fn unsigned(n: u128, hi: u64, lo: u64) -> (u64, u64, u128) {
        (
            xdr::int128_helpers::u128_hi(n),
            xdr::int128_helpers::u128_lo(n),
            xdr::int128_helpers::u128_from_pieces(hi, lo),
        )
    }

    pub fn schema(e: Env) -> (String, String, u32, String, String) {
        (
            String::from_str(&e, VERSION.pkg),
            String::from_str(&e, VERSION.xdr),
            XDR_FILES_SHA256.len() as u32,
            String::from_str(&e, XDR_FILES_SHA256[0].0),
            String::from_str(&e, XDR_FILES_SHA256[0].1),
        )
    }

    pub fn tags(e: Env, code: u32) -> (String, String, i32, i32, u32, u32, u32) {
        (
            String::from_str(&e, Name::name(&ScValType::I128)),
            String::from_str(&e, ScVal::Error(ScError::Contract(code)).name()),
            Discriminant::discriminant(&ScVal::U32(code)) as i32,
            ScError::Storage(ScErrorCode::MissingValue).discriminant() as i32,
            enum_count::<ScValType>(),
            enum_count::<ScErrorType>(),
            values::<ScVal>(),
        )
    }

    pub fn valid(n: i64) -> (bool, bool, bool, bool) {
        (
            Validate::validate(&ScVal::Vec(None)).is_err(),
            ScVal::LedgerKeyNonce(ScNonceKey { nonce: n })
                .validate()
                .is_ok(),
            Val::can_represent_scval(&ScVal::LedgerKeyNonce(ScNonceKey { nonce: n })),
            Val::can_represent_scval_recursive(&ScVal::I128(Int128Parts { hi: n, lo: 1 })),
        )
    }

    pub fn limits() -> Limits {
        (
            (
                xdr::AUTH_MSG_FLAG_FLOW_CONTROL_BYTES_REQUESTED,
                xdr::CONTRACT_COST_COUNT_LIMIT,
                xdr::LIQUIDITY_POOL_FEE_V18,
                xdr::MASK_ACCOUNT_FLAGS,
                xdr::MASK_ACCOUNT_FLAGS_V17,
                xdr::MASK_CLAIMABLE_BALANCE_FLAGS,
            ),
            (
                xdr::MASK_LEDGER_HEADER_FLAGS,
                xdr::MASK_OFFERENTRY_FLAGS,
                xdr::MASK_TRUSTLINE_FLAGS,
                xdr::MASK_TRUSTLINE_FLAGS_V13,
                xdr::MASK_TRUSTLINE_FLAGS_V17,
                xdr::MAX_OPS_PER_TX,
            ),
            (
                xdr::MAX_SIGNERS,
                xdr::SCSYMBOL_LIMIT,
                xdr::SC_SPEC_DOC_LIMIT,
                xdr::SC_SPEC_TYPE_NAME_LIMIT,
                xdr::TX_ADVERT_VECTOR_MAX_SIZE,
                xdr::TX_DEMAND_VECTOR_MAX_SIZE,
            ),
        )
    }

    pub fn raw_limits() -> Limits {
        (
            (
                xdr::r#const::AUTH_MSG_FLAG_FLOW_CONTROL_BYTES_REQUESTED,
                xdr::r#const::CONTRACT_COST_COUNT_LIMIT,
                xdr::r#const::LIQUIDITY_POOL_FEE_V18,
                xdr::r#const::MASK_ACCOUNT_FLAGS,
                xdr::r#const::MASK_ACCOUNT_FLAGS_V17,
                xdr::r#const::MASK_CLAIMABLE_BALANCE_FLAGS,
            ),
            (
                xdr::r#const::MASK_LEDGER_HEADER_FLAGS,
                xdr::r#const::MASK_OFFERENTRY_FLAGS,
                xdr::r#const::MASK_TRUSTLINE_FLAGS,
                xdr::r#const::MASK_TRUSTLINE_FLAGS_V13,
                xdr::r#const::MASK_TRUSTLINE_FLAGS_V17,
                xdr::r#const::MAX_OPS_PER_TX,
            ),
            (
                xdr::r#const::MAX_SIGNERS,
                xdr::r#const::SCSYMBOL_LIMIT,
                xdr::r#const::SC_SPEC_DOC_LIMIT,
                xdr::r#const::SC_SPEC_TYPE_NAME_LIMIT,
                xdr::r#const::TX_ADVERT_VECTOR_MAX_SIZE,
                xdr::r#const::TX_DEMAND_VECTOR_MAX_SIZE,
            ),
        )
    }

    pub fn round_trip(e: Env, n: u32) -> u32 {
        let b = n.to_xdr(&e);
        assert!(b.len() == 8);
        assert!(b.get_unchecked(3) == 3u8);
        assert!(b.get_unchecked(7) == n as u8);
        assert!(i32::from_xdr(&e, &b).is_err());
        u32::from_xdr(&e, &b).unwrap()
    }

    pub fn pack_code(e: Env, n: u32, blank: bool) -> (Bytes, Bytes, Bytes, Bytes) {
        let word = n.to_be_bytes();
        let v = if blank {
            Val::from_void().to_val()
        } else {
            Val::from_u32(n).to_val()
        };
        (
            <[u8; 4] as ToXdr>::to_xdr(word, &e),
            ToXdr::to_xdr(&word[1..], &e),
            "Code".to_xdr(&e),
            Option::<Val>::to_xdr(Some(v), &e),
        )
    }

    pub fn unpack_code(e: Env, packet: Bytes, qualified: bool) -> Option<u32> {
        let raw = if qualified {
            <[u8; 4] as FromXdr>::from_xdr(&e, &packet)
        } else {
            <[u8; 4]>::from_xdr(&e, &packet)
        };
        match raw {
            Ok(word) => Some(u32::from_be_bytes(word)),
            Err(_) => None,
        }
    }

    pub fn wire_errors(code: u32) -> (u64, u64, u64, u64, u64, u64) {
        let raw: ScError = ScError::Contract(code);
        let b = Val::from(&raw);
        let a = Val::from(raw);
        let c = Error::from(ScError::Storage(ScErrorCode::MissingValue));
        let d = Error::from((ScErrorType::VARIANTS[3], ScErrorCode::VARIANTS[3]));
        let wire: xdr::Error = if code == 0 {
            xdr::Error::Invalid
        } else {
            xdr::Error::from(c)
        };
        let bad = Error::from(wire);
        let depth = Error::from(xdr::Error::DepthLimitExceeded);
        (
            a.get_payload(),
            b.get_payload(),
            Val::from(c).get_payload(),
            Val::from(d).get_payload(),
            Val::from(bad).get_payload(),
            Val::from(depth).get_payload(),
        )
    }

    pub fn xdr_names(e: Env) -> (u32, u32, String, String, String, i32) {
        (
            ScError::VARIANTS.len() as u32,
            ScErrorType::VARIANTS_STR.len() as u32,
            String::from_str(&e, ScErrorCode::VARIANTS[3].name()),
            String::from_str(&e, ScVal::VARIANTS_STR[3]),
            String::from_str(&e, ScValType::VARIANTS[4].name()),
            ScError::VARIANTS[3] as i32,
        )
    }
}
