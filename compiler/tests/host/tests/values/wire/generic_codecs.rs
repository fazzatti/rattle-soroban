#![no_std]

// Neither owner has an SDK contracttype. Only the chosen conversion
// determines the SDK word, including when a key or a field is generic.
use soroban_sdk::{
    contract, contractimpl, contracttype,
    unwrap::UnwrapOptimized,
    xdr::{FromXdr, ToXdr},
    Bytes, ConversionError, Env, Error, FromVal, IntoVal, Map, TryFromVal, Val, Vec,
};

#[derive(Clone)]
struct Packet<T>(T);

impl<T: IntoVal<Env, Val>> TryFromVal<Env, Packet<T>> for Val {
    type Error = ConversionError;

    fn try_from_val(e: &Env, packet: &Packet<T>) -> Result<Self, Self::Error> {
        Ok(packet.0.into_val(e))
    }
}

impl<T: TryFromVal<Env, Val>> TryFromVal<Env, Val> for Packet<T> {
    type Error = ConversionError;

    fn try_from_val(e: &Env, raw: &Val) -> Result<Self, Self::Error> {
        match T::try_from_val(e, raw) {
            Ok(n) => Ok(Self(n)),
            Err(_) => Err(ConversionError),
        }
    }
}

#[derive(Clone)]
enum Bucket<T> {
    Empty,
    Full(T),
}

impl<T: IntoVal<Env, Val>> TryFromVal<Env, Bucket<T>> for Val {
    type Error = Error;

    fn try_from_val(e: &Env, bucket: &Bucket<T>) -> Result<Self, Self::Error> {
        match bucket {
            Bucket::Empty => Ok(().into_val(e)),
            Bucket::Full(n) => Ok(n.into_val(e)),
        }
    }
}

impl<T: TryFromVal<Env, Val>> TryFromVal<Env, Val> for Bucket<T> {
    type Error = Error;

    fn try_from_val(e: &Env, raw: &Val) -> Result<Self, Self::Error> {
        if raw.is_void() {
            return Ok(Self::Empty);
        }
        match T::try_from_val(e, raw) {
            Ok(n) => Ok(Self::Full(n)),
            Err(_) => Err(Error::from_contract_error(19)),
        }
    }
}

fn accepted<E>(value: Result<u32, E>) -> bool {
    value.is_ok()
}

fn take_packet<T>(packet: Packet<T>) -> T {
    packet.0
}

#[contract]
pub struct Codecs;

#[contracttype]
#[derive(Clone)]
pub struct Report {
    pub n: Count,
}

type Count = <Option<u32> as UnwrapOptimized>::Output;

#[contractimpl]
impl Codecs {
    // A ConversionError can flow through local generic code. The host
    // receives only the result of converting that marker to an SDK Error.
    pub fn markers(e: Env, raw: Val) -> (bool, Report, u32) {
        let valid = accepted(u32::try_from_val(&e, &raw));
        let code = match u32::try_from_val(&e, &raw) {
            Ok(n) => take_packet(Packet(n)),
            Err(e) => {
                let marker: ConversionError = take_packet(Packet(e));
                Error::from(marker).get_code()
            }
        };
        (valid, Report { n: code }, e.ledger().sequence())
    }

    pub fn packet(e: Env, n: u32, flag: bool) -> (u32, bool, u32, bool) {
        let mut row = Vec::<Packet<u32>>::from_array(&e, [Packet(0u32)]);
        row.set(0, Packet(n));
        let mut table = Map::<Packet<u32>, Packet<bool>>::new(&e);
        table.set(Packet(n), Packet(flag));
        let first = row.get_unchecked(0);
        let found = table.get(Packet(n)).unwrap();
        let word: Val = (Packet(n), Packet(flag)).into_val(&e);
        let (a, b) = <(Packet<u32>, Packet<bool>)>::from_val(&e, &word);
        (first.0, found.0, a.0, b.0)
    }

    pub fn slot(e: Env, raw: Val, index: u32) -> (bool, Option<u32>) {
        let row = Vec::<Packet<u32>>::from_val(&e, &raw);
        match row.try_get(index) {
            Ok(Some(packet)) => (true, Some(packet.0)),
            Ok(None) => (true, None),
            Err(_) => (false, None),
        }
    }

    pub fn bucket(e: Env, n: u32) -> (u32, bool) {
        let mut row = Vec::<Bucket<u32>>::new(&e);
        row.push_back(Bucket::Full(n));
        row.push_back(Bucket::Empty);
        let first = match row.get_unchecked(0) {
            Bucket::Full(value) => value,
            Bucket::Empty => 0,
        };
        (first, matches!(row.try_get(1), Ok(Some(Bucket::Empty))))
    }

    pub fn store(e: Env, n: u32) -> (Option<u32>, u32, bool) {
        let s = e.storage().instance();
        let key = Packet(n);
        s.set(&key, &Some(Packet(n)));
        let plain = s.get::<_, u32>(&n).unwrap();
        let saved = s.get::<_, Option<Packet<u32>>>(&key).unwrap().unwrap();
        s.set(&key, &None::<Packet<u32>>);
        let empty = s.get::<_, Option<Packet<u32>>>(&n);
        (Some(saved.0), plain, matches!(empty, Some(None)))
    }

    pub fn xdr(e: Env, n: u32) -> (Bytes, u32) {
        let encoded = <Packet<u32> as ToXdr>::to_xdr(Packet(n), &e);
        let decoded = Packet::<u32>::from_xdr(&e, &encoded).unwrap();
        (encoded, decoded.0)
    }
}
