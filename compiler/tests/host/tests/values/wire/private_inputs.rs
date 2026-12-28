#![no_std]

// Compare nested conversion order with the SDK's real guest implementations.
// Each conversion has one observable effect, even on a rejected input.
use soroban_sdk::xdr::{FromXdr, ScError, ScErrorType, ToXdr};
use soroban_sdk::{
    contract, contractclient, contractimpl, xdr, Address, ConversionError, Env, Error, FromVal,
    IntoVal, Symbol, TryFromVal, TryIntoVal, Val, Vec,
};

struct Digit(u32);

fn count(e: &Env) {
    let s = e.storage().instance();
    let calls = s.get::<_, u32>(&1u32).unwrap_or(0);
    s.set(&1u32, &(calls + 1));
}

impl TryFromVal<Env, Val> for Digit {
    type Error = ConversionError;
    fn try_from_val(e: &Env, raw: &Val) -> Result<Self, Self::Error> {
        count(e);
        let n = u32::try_from_val(e, raw)?;
        if n < 10 {
            Ok(Self(n))
        } else {
            Err(ConversionError)
        }
    }
}

impl TryFromVal<Env, Digit> for Val {
    type Error = ConversionError;
    fn try_from_val(e: &Env, digit: &Digit) -> Result<Self, Self::Error> {
        count(e);
        if digit.0 < 10 {
            Ok(digit.0.into_val(e))
        } else {
            Err(ConversionError)
        }
    }
}

// Return a codec error for an invalid tag or an over-budget input, and
// retain a distinct business error for the second conversion.
struct Reading(u32);

impl TryFromVal<Env, Val> for Reading {
    type Error = xdr::Error;
    fn try_from_val(e: &Env, raw: &Val) -> Result<Self, Self::Error> {
        count(e);
        match u32::try_from_val(e, raw) {
            Ok(98) => Err(xdr::Error::DepthLimitExceeded),
            Ok(99) => Err(xdr::Error::LengthLimitExceeded),
            Ok(n) => Ok(Self(n)),
            Err(_) => Err(xdr::Error::Invalid),
        }
    }
}

impl TryFromVal<Env, u32> for Reading {
    type Error = ScError;
    fn try_from_val(_: &Env, n: &u32) -> Result<Self, Self::Error> {
        if *n < 10 {
            Ok(Self(*n))
        } else {
            Err(ScError::Contract(*n))
        }
    }
}

fn validate(e: &Env, raw: Val, grouped: bool) -> Result<u32, Error> {
    let n = if grouped {
        let packed: Val = (raw, 0u32).into_val(e);
        let pair: (Reading, u32) = <(Reading, u32)>::try_from_val(e, &packed)?;
        pair.0 .0
    } else {
        Reading::try_from_val(e, &raw)?.0
    };
    Ok(Reading::try_from_val(e, &n)?.0)
}

fn pair_status(pair: Result<(Digit, Digit), Error>) -> u32 {
    match pair {
        Ok((a, b)) => a.0 * 10 + b.0,
        Err(error) => 100 + error.get_code(),
    }
}

// Each client calls the same responder. The error conversion is local
// to the caller and the private success decoder touches storage.
#[allow(dead_code)] // Only the generated client is called.
#[contractclient(name = "WordClient")]
trait WordReplies {
    fn mix(first: Digit, later: u32) -> Digit;
    fn maybe_digit(v: Option<Digit>) -> Option<Digit>;
    fn small() -> Digit;
    fn large() -> Result<Digit, Val>;
    fn other() -> Digit;
    fn reject() -> Result<Digit, Val>;
}

#[allow(dead_code)] // Only the generated client is called.
#[contractclient(name = "MarkerClient")]
trait MarkerReplies {
    fn reject() -> Result<Digit, ConversionError>;
}

#[allow(dead_code)] // Only the generated client is called.
#[contractclient(name = "CodecClient")]
trait CodecReplies {
    fn reject() -> Result<Digit, xdr::Error>;
}

#[contract]
pub struct PrivateInputs;

#[contractimpl]
impl PrivateInputs {
    pub fn validate_word(e: Env, raw: Val, grouped: bool) -> u32 {
        match validate(&e, raw, grouped) {
            Ok(n) => n,
            Err(err) if err.is_type(ScErrorType::Contract) => 100 + err.get_code(),
            Err(err) if err.is_type(ScErrorType::Value) => 200 + err.get_code(),
            Err(err) if err.is_type(ScErrorType::Context) => 300 + err.get_code(),
            Err(_) => 400,
        }
    }

    pub fn maybe(e: Env, raw: Val) -> u32 {
        let r: Result<Option<Digit>, ConversionError> = raw.try_into_val(&e);
        match r {
            Ok(Some(d)) => d.0,
            Ok(None) => 10,
            Err(_) => 11,
        }
    }

    pub fn opt_word(e: Env, n: u32) -> Val {
        let d = if n == 100 { None } else { Some(Digit(n)) };
        let encoded: Result<Val, ConversionError> = d.try_into_val(&e);
        match encoded {
            Ok(v) => v,
            Err(_) => false.into_val(&e),
        }
    }

    pub fn read_pair(e: Env, raw: Val) -> u32 {
        let r: Result<(Digit, Digit), Error> = raw.try_into_val(&e);
        pair_status(r)
    }

    pub fn save_pair(e: Env, a: u32, b: u32) -> bool {
        let r: Result<Val, Error> = (Digit(a), Digit(b)).try_into_val(&e);
        match r {
            Ok(raw) => {
                e.storage().instance().set(&2u32, &raw);
                true
            }
            Err(_) => false,
        }
    }

    pub fn read_words(e: Env, raw: Val) -> u32 {
        let second: Val = 9u32.into_val(&e);
        let input = [raw, second];
        let r: Result<(Digit, Digit), Error> = input.try_into_val(&e);
        pair_status(r)
    }

    pub fn words(e: Env, a: u32, b: u32) -> bool {
        let r: Result<[Val; 3], Error> = (Digit(a), Digit(b)).try_into_val(&e);
        match r {
            Ok(data) => data[2].is_void() && u32::from_val(&e, &data[1]) == b,
            Err(_) => false,
        }
    }

    pub fn tagged(e: Env, raw: Val) -> u32 {
        let r: Result<Result<Digit, Error>, Error> = raw.try_into_val(&e);
        match r {
            Ok(Ok(d)) => d.0,
            Ok(Err(err)) => err.get_code(),
            Err(_) => 100,
        }
    }

    pub fn wrap(e: Env, n: u32) -> u32 {
        let r: Result<Digit, Error> = if n == 100 {
            Err(Error::from_contract_error(42))
        } else {
            Ok(Digit(n))
        };
        let word: Result<Val, Error> = r.try_into_val(&e);
        match word {
            Ok(v) => match Error::try_from_val(&e, &v) {
                Ok(error) => error.get_code(),
                Err(_) => u32::from_val(&e, &v),
            },
            Err(_) => 100,
        }
    }

    pub fn stored(e: Env, raw: Val) -> u32 {
        let store = e.storage().instance();
        store.set(&3u32, &raw);
        match store.get::<_, Option<Digit>>(&3u32) {
            Some(Some(d)) => d.0,
            Some(None) => 10,
            None => 11,
        }
    }

    pub fn serialized(e: Env, n: u32) -> u32 {
        let bytes = Digit(n).to_xdr(&e);
        let d = Digit::from_xdr(&e, &bytes).unwrap();
        d.0
    }

    // The value expression must observe the counter before the key encoder.
    pub fn order(e: Env) -> bool {
        let s = e.storage().instance();
        let before = s.get::<_, u32>(&1u32).unwrap_or(0);
        s.set(&Digit(5), &s.get::<_, u32>(&1u32).unwrap_or(0));
        s.get::<_, u32>(&5u32).unwrap() == before
    }

    // The decoder must finish *before* the eager default observes the counter.
    pub fn eager(e: Env) -> u32 {
        let s = e.storage().instance();
        s.set(&7u32, &4u32);
        let before = s.get::<_, u32>(&1u32).unwrap_or(0);
        let item = s.get::<_, Digit>(&7u32).unwrap_or({
            let now = s.get::<_, u32>(&1u32).unwrap();
            s.set(&8u32, &(now - before));
            Digit(8)
        });
        item.0 + s.get::<_, u32>(&8u32).unwrap()
    }

    pub fn generated(e: Env, to: Address, mode: u32) -> u32 {
        let words = WordClient::new(&e, &to);
        if mode == 0 {
            let d = words.small();
            return d.0;
        }
        if mode == 1 {
            let d = words.large();
            return d.0;
        }
        if mode == 2 {
            return match words.try_small() {
                Ok(Ok(d)) => d.0,
                _ => 11,
            };
        }
        if mode == 3 {
            return match words.try_large() {
                Ok(Err(_)) => 10,
                _ => 11,
            };
        }
        if mode == 4 {
            return match words.try_other() {
                Ok(Err(_)) => 10,
                _ => 11,
            };
        }
        if mode == 5 {
            return match words.try_reject() {
                Err(Ok(word)) => Error::from_val(&e, &word).get_code(),
                _ => 11,
            };
        }
        if mode == 6 {
            let markers = MarkerClient::new(&e, &to);
            return match MarkerClient::try_reject(&markers) {
                Err(Ok(marker)) => Error::from(marker).get_code() + 100,
                _ => 11,
            };
        }
        if mode == 8 {
            let store = e.storage().instance();
            let before = store.get::<_, u32>(&1u32).unwrap_or(0);
            let d = words.mix(
                &Digit(3),
                &(store.get::<_, u32>(&1u32).unwrap_or(0) - before),
            );
            return d.0;
        }
        if mode == 9 {
            return if words.try_mix(&Digit(15), &1u32).is_err() {
                10
            } else {
                11
            };
        }
        if mode == 10 {
            let d = words.maybe_digit(&Some(Digit(6))).unwrap();
            return d.0;
        }
        if mode == 11 {
            return if words.try_maybe_digit(&None).unwrap().unwrap().is_none() {
                10
            } else {
                11
            };
        }
        match CodecClient::new(&e, &to).try_reject() {
            Err(Ok(marker)) => Error::from(marker).get_code() + 200,
            _ => 11,
        }
    }

    pub fn caller(e: Env, to: Address, method: Symbol, mode: u32) -> u32 {
        let args: Vec<Val> = Vec::new(&e);
        if mode == 0 {
            let value = e.invoke_contract::<Digit>(&to, &method, args);
            return value.0;
        }
        if mode == 1 {
            return match e.try_invoke_contract::<Digit, Val>(&to, &method, args) {
                Ok(Ok(value)) => value.0,
                Ok(Err(_)) => 10,
                Err(Ok(word)) => Error::from_val(&e, &word).get_code(),
                Err(Err(_)) => 11,
            };
        }
        if mode == 2 {
            return match e.try_invoke_contract::<Digit, ConversionError>(&to, &method, args) {
                Ok(Ok(value)) => value.0,
                Ok(Err(_)) => 10,
                Err(Ok(marker)) => Error::from(marker).get_code() + 100,
                Err(Err(_)) => 11,
            };
        }
        match e.try_invoke_contract::<Digit, xdr::Error>(&to, &method, args) {
            Ok(Ok(value)) => value.0,
            Ok(Err(_)) => 10,
            Err(Ok(marker)) => Error::from(marker).get_code() + 200,
            Err(Err(_)) => 11,
        }
    }
}
