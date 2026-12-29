#![no_std]
use core::borrow::Borrow;
use core::convert::Infallible;
use soroban_sdk::{
    contract, contractimpl, Address, Bytes, BytesN, ContractExecutable, ConversionError, Duration,
    Env, Error, Executable, Map, MuxedAddress, String, Symbol, Timepoint, TryFromVal, TryIntoVal,
    Val, Vec, I256, U256,
};

#[contract]
pub struct Routing;

#[contractimpl]
impl Routing {
    pub fn constant(e: Env) -> (Address, MuxedAddress) {
        let a = Address::from_str(
            &e,
            "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
        );
        let b = MuxedAddress::from_str(
            &e,
            "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
        );
        (a, b)
    }

    pub fn parse(s: String) -> (Address, Address) {
        (
            Address::from_string(&s),
            Address::from_string_bytes(&s.to_bytes()),
        )
    }

    pub fn route(s: String) -> (MuxedAddress, MuxedAddress) {
        (
            MuxedAddress::from_string(&s),
            MuxedAddress::from_string_bytes(&s.to_bytes()),
        )
    }

    pub fn address(a: Address) -> (String, Val, Val, Address) {
        (
            a.to_string(),
            *a.as_val(),
            a.to_val(),
            a.env().current_contract_address(),
        )
    }

    pub fn inspect(to: MuxedAddress) -> (Address, Option<u64>, String, Val, Val, u32) {
        (
            to.address(),
            to.id(),
            to.to_strkey(),
            *to.as_val(),
            to.to_val(),
            to.env().ledger().sequence(),
        )
    }

    pub fn destinations(
        base: Address,
        to: MuxedAddress,
    ) -> (
        MuxedAddress,
        MuxedAddress,
        MuxedAddress,
        Option<u64>,
        Option<u64>,
    ) {
        let borrowed = MuxedAddress::from(&base);
        let moved: MuxedAddress = base.into();
        let copied = MuxedAddress::from(&to);
        let plain = borrowed.id();
        let muxed = copied.id();
        (borrowed, moved, copied, plain, muxed)
    }

    pub fn handles(
        v: Vec<BytesN<4>>,
        m: Map<Symbol, Val>,
        fixed: BytesN<4>,
        text: String,
    ) -> (Val, Val, Val, Val, Val, u32) {
        let shared: &Bytes = fixed.as_ref();
        let size = shared.len();
        let borrowed: &Bytes = fixed.borrow();
        let data = borrowed.clone();
        let sequence: Val = v.into();
        (
            sequence,
            Val::from(m),
            data.into(),
            Val::from(fixed),
            text.into(),
            size,
        )
    }

    pub fn lazy(e: Env, raw: Vec<Val>, m: Map<Symbol, Val>) -> (Val, Val, bool) {
        let typed: Result<Vec<u32>, Infallible> = Vec::<u32>::try_from_val(&e, &&raw);
        let items = typed.unwrap();
        let valid = items.try_first().is_ok();
        let words: Result<Vec<Val>, Infallible> = items.try_into_val(&e);
        let map: Result<Val, Infallible> = m.try_into_val(&e);
        (Val::from(words.unwrap()), map.unwrap(), valid)
    }

    pub fn present(a: Address) -> (bool, bool) {
        (a.exists(), a.executable().is_some())
    }

    pub fn deployed(a: Address) -> Option<Executable> {
        a.executable()
    }

    pub fn category(code: Executable) -> u32 {
        match code {
            Executable::Wasm(_) => 1,
            Executable::StellarAsset => 2,
            Executable::Account => 3,
        }
    }

    pub fn code_owner(code: ContractExecutable) -> Option<Address> {
        match code {
            ContractExecutable::Wasm(_) => None,
            ContractExecutable::ExternalRef(reference) => Some(reference.owner),
        }
    }

    pub fn selector(context: soroban_sdk::auth::ContractContext) -> Symbol {
        context.fn_name
    }

    pub fn normalize(raw: Val) -> (bool, Val, Error) {
        let probe = Error::try_from(&raw);
        let mut decoded = match probe {
            Ok(value) => value,
            Err(err) => Error::from(err),
        };
        let mut copy = Val::VOID.to_val();
        *copy.as_mut() = *decoded.as_ref();
        let marker: ConversionError = decoded.into();
        *decoded.as_mut() = Val::from(Error::from(marker));
        let checked: Result<Error, ConversionError> = raw.try_into();
        (checked.is_ok(), *copy.as_ref(), decoded)
    }

    pub fn snapshot(
        at: Timepoint,
        ttl: Duration,
        delta: I256,
        total: U256,
    ) -> (Timepoint, Duration, I256, U256) {
        (
            Timepoint::from(&at),
            (&ttl).into(),
            I256::from(&delta),
            (&total).into(),
        )
    }

    pub fn limit(x: Bytes, lo: Bytes, hi: Bytes) -> (Bytes, bool, bool, bool) {
        let original = x.to_val();
        let a = lo.to_val();
        let b = hi.to_val();
        let min = lo.clone().min(hi.clone());
        let max = lo.clone().max(hi.clone());
        let bounded = x.clamp(lo, hi);
        let kept = bounded.to_val().shallow_eq(&original);
        (
            bounded,
            kept,
            min.to_val().shallow_eq(&a),
            max.to_val().shallow_eq(&b),
        )
    }
}
