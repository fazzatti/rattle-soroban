#![no_std]
use soroban_sdk::{
    assert_with_error, contract, contracterror, contractevent, contractimpl,
    iter::UnwrappedEnumerable,
    map, panic_with_error,
    prng::{Fill, Gen, GenLen, GenRange, Shuffle, ToShuffled},
    unwrap::UnwrapOptimized,
    xdr::{FromXdr, ToXdr, WriteXdr},
    Bytes, BytesN, ConstructorArgs, ConversionError, Env, Event, FromVal, IntoVal, Map, Topics,
    TryFromVal, TryIntoVal, Val, Vec,
};
use soroban_sdk::{
    xdr::{ScError, ScErrorCode, ScErrorType},
    Address, Error, InvokeError, String, Symbol,
};

#[contractevent(topics = ["parcel", "scan"])]
pub struct Scan {
    #[topic]
    pub route: u32,
    pub station: u32,
    pub final_stop: bool,
}

#[contractevent(data_format = "vec")]
pub struct Parcel {
    pub id: u32,
    pub weight: u64,
}

#[contractevent(data_format = "single-value")]
pub struct Delivered {
    pub id: u32,
}

fn options<T: ConstructorArgs>(e: &Env, args: T) -> Vec<Val> {
    args.into_val(e)
}

fn tags<T: Topics>(e: &Env, keys: T) -> Vec<Val> {
    keys.into_val(e)
}

#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum PriceError {
    TooLarge = 3,
}

type Quote = Result<u32, PriceError>;
type QuoteRow = (Quote, bool);

fn serialize<T: soroban_sdk::xdr::ReadXdr + WriteXdr + ToXdr>(e: &Env, n: T) -> Bytes {
    ToXdr::to_xdr(n, e)
}

#[contract]
pub struct Extensions;

#[contractimpl]
impl Extensions {
    pub fn tiers(e: Env, first: u32) -> Map<u32, u32> {
        assert_with_error!(&e, first < u32::MAX, PriceError::TooLarge);
        map![&e, (1u32, first), (2u32, first + 1)]
    }

    pub fn header(e: Env, word: u32) -> (BytesN<4>, Bytes, Val, u32) {
        let data = word.to_be_bytes();
        let fixed = BytesN::<4>::from_val(&e, &data);
        let copy: [u8; 4] = FromVal::from_val(&e, &fixed);
        let suffix = &copy[1..];
        let payload: Bytes = suffix.into_val(&e);
        let raw: Val = copy.into_val(&e);
        let back = <[u8; 4]>::try_from_val(&e, &fixed).unwrap();
        (fixed, payload, raw, u32::from_be_bytes(back))
    }

    pub fn inspect(e: Env, raw: Val) -> (Option<u32>, bool, u32) {
        let checked: Result<[u8; 4], Error> = raw.try_into_val(&e);
        match checked {
            Ok(bytes) => (Some(u32::from_be_bytes(bytes)), false, 0),
            Err(error) => (None, error.is_type(ScErrorType::Value), error.get_code()),
        }
    }

    pub fn require_header(e: Env, raw: Val) -> u32 {
        let data = <[u8; 4]>::from_val(&e, &raw);
        u32::from_be_bytes(data)
    }

    pub fn labels(e: Env) -> (String, Bytes, Val) {
        let text = "crème";
        let label: String = text.into_val(&e);
        let bytes = Bytes::from_val(&e, &text);
        (label, bytes, text.into_val(&e))
    }

    pub fn category(code: u32) -> (u32, bool, bool, bool, bool) {
        let a = Error::from_contract_error(code);
        let b = Error::from_type_and_code(ScErrorType::Value, ScErrorCode::UnexpectedSize);
        let c = Error::from_scerror(ScError::Storage(ScErrorCode::MissingValue));
        let d = Error::from_scerror(ScError::Contract(code));
        (
            a.get_code(),
            a.is_type(ScErrorType::Contract),
            b.is_code(ScErrorCode::UnexpectedSize),
            b.is_type(ScErrorType::Storage),
            c.is_type(ScErrorType::Storage) && d.get_code() == code,
        )
    }

    pub fn convert(e: Env, raw: Val) -> (Option<u32>, bool, u32) {
        let a = u32::try_from_val(&e, &raw);
        let b: Result<u32, ConversionError> = raw.try_into_val(&e);
        let c: Result<u32, _> = TryFromVal::try_from_val(&e, &raw);
        (a.ok(), b.is_err(), c.unwrap_or(7))
    }

    pub fn require(e: Env, raw: Val) -> (u32, u32, u32, Val) {
        let a: u32 = FromVal::from_val(&e, &raw);
        let b: u32 = raw.try_into_val(&e).unwrap_optimized();
        let c = u32::try_from_val(&e, &raw).expect_optimized("expected u32");
        (a, b, c, IntoVal::into_val(&a, &e))
    }

    pub fn nested(e: Env, raw: Val) -> bool {
        Vec::<u32>::try_from_val(&e, &raw).is_ok()
    }

    pub fn encode(e: Env, n: u32) -> (Bytes, Option<u32>) {
        let bytes = serialize(&e, n);
        let parsed = u32::from_xdr(&e, &bytes);
        (bytes, parsed.ok())
    }

    pub fn decode(e: Env, bytes: Bytes) -> Option<u32> {
        let decoded: Result<u32, ConversionError> = FromXdr::from_xdr(&e, &bytes);
        decoded.ok()
    }

    pub fn total(xs: Vec<u32>, n: u32) -> u32 {
        assert!(xs.len() <= 4);
        xs.try_iter().unwrapped().take(n as usize).sum()
    }

    pub fn record(e: Env, route: u32, station: u32, final_stop: bool) -> (Vec<Val>, Val) {
        let scan = Scan {
            final_stop,
            station,
            route,
        };
        let topics = Event::topics(&scan, &e);
        let data = scan.data(&e);
        e.events().publish_event(&scan);
        (topics, data)
    }

    pub fn parcel(e: Env, id: u32, weight: u64) -> (Val, Val) {
        let p = Parcel { id, weight };
        let d = Delivered { id };
        p.publish(&e);
        Event::publish(&d, &e);
        (Event::data(&p, &e), d.data(&e))
    }

    pub fn pack(e: Env, a: u32, b: bool) -> (Vec<Val>, Vec<Val>) {
        (options(&e, (a, b)), tags(&e, (b, a)))
    }

    pub fn draw(e: Env, seed: BytesN<32>) -> (u64, u64, Bytes, BytesN<8>, u64) {
        let rng = e.prng();
        rng.seed(seed.into_bytes());
        let any: u64 = Gen::gen(&rng);
        let limited: u64 = GenRange::gen_range(&rng, 2..=20);
        let bytes: Bytes = GenLen::gen_len(&rng, 9);
        let fixed = BytesN::<8>::gen(&rng);
        let mut last = 0u64;
        last.fill(&rng);
        (any, limited, bytes, fixed, last)
    }

    pub fn order(e: Env, seed: BytesN<32>, xs: Vec<u32>) -> (Vec<u32>, Vec<u32>) {
        let rng = e.prng();
        rng.seed(seed.into_bytes());
        let mut changed = xs.clone();
        Shuffle::shuffle(&mut changed, &rng);
        (changed, ToShuffled::to_shuffled(&xs, &rng))
    }

    // Exercise SDK PartialEq for a host failure, including its Abort normalization.
    pub fn read_header(e: Env, target: Address, method: Symbol, args: Vec<Val>) -> (u32, u32) {
        match e.try_invoke_contract::<[u8; 4], InvokeError>(&target, &method, args) {
            Ok(Ok(bytes)) => (0, u32::from_be_bytes(bytes)),
            Ok(Err(error)) if error.is_type(ScErrorType::Value) => (1, error.get_code()),
            Err(Ok(InvokeError::Contract(code))) => (2, code),
            Err(Ok(failure)) => (if failure == InvokeError::Abort { 3 } else { 4 }, 0),
            _ => (4, 0),
        }
    }

    pub fn read_price(e: Env, target: Address, method: Symbol, args: Vec<Val>) -> (u32, u32) {
        match e.try_invoke_contract::<u32, PriceError>(&target, &method, args) {
            Ok(Ok(price)) => (0, price),
            Ok(Err(_)) => (1, 0),
            Err(Ok(PriceError::TooLarge)) => (2, 3),
            Err(Err(InvokeError::Contract(code))) => (3, code),
            Err(Err(failure)) => (4, u32::from(failure != InvokeError::Abort)),
        }
    }

    pub fn quote(e: Env, raw: Val) -> (u32, u32, Option<Error>) {
        let decoded: Result<Quote, Error> = raw.try_into_val(&e);
        match decoded {
            Ok(Ok(price)) => (0, price, None),
            Ok(Err(PriceError::TooLarge)) => (1, 3, None),
            Err(error) => (2, 0, Some(error)),
        }
    }

    pub fn queued(items: Vec<Quote>) -> (u32, u32, Option<Error>, u32) {
        let mut queue = items;
        let first: Result<Option<Quote>, Error> = queue.try_pop_front();
        let left = queue.len();
        match first {
            Ok(Some(Ok(price))) => (0, price, None, left),
            Ok(Some(Err(PriceError::TooLarge))) => (1, 3, None, left),
            Err(error) => (2, 0, Some(error), left),
            Ok(None) => (3, 0, None, left),
        }
    }

    pub fn listed(prices: Map<u32, Option<Quote>>, key: u32) -> (u32, u32, Option<Error>) {
        match prices.try_get(key) {
            Ok(Some(Some(Ok(price)))) => (0, price, None),
            Ok(Some(Some(Err(PriceError::TooLarge)))) => (1, 3, None),
            Err(error) => (2, 0, Some(error)),
            Ok(None) => (3, 0, None),
            Ok(Some(None)) => (4, 0, None),
        }
    }

    pub fn amount(e: Env, raw: Val) -> (u32, Val, Option<Error>) {
        if let Ok(n) = i64::try_from_val(&e, &raw) {
            let value: Result<Val, Error> = n.try_into_val(&e);
            return (1, value.unwrap(), None);
        }
        if let Ok(n) = u64::try_from_val(&e, &raw) {
            let value: Result<Val, Error> = n.try_into_val(&e);
            return (2, value.unwrap(), None);
        }
        if let Ok(n) = i128::try_from_val(&e, &raw) {
            let value: Result<Val, Error> = n.try_into_val(&e);
            return (3, value.unwrap(), None);
        }
        let unsigned: Result<u128, Error> = raw.try_into_val(&e);
        match unsigned {
            Ok(n) => {
                let value: Result<Val, Error> = n.try_into_val(&e);
                (4, value.unwrap(), None)
            }
            Err(error) => (0, raw, Some(error)),
        }
    }

    pub fn next_amount(items: Vec<i128>) -> (Option<i128>, Option<Error>, u32) {
        let mut pending = items;
        let first: Result<Option<i128>, Error> = pending.try_pop_front();
        let left = pending.len();
        match first {
            Ok(value) => (value, None, left),
            Err(error) => (None, Some(error), left),
        }
    }

    pub fn contract_error(raw: Error, borrowed: bool) -> (bool, Error) {
        let decoded: Result<PriceError, Error> = if borrowed {
            PriceError::try_from(&raw)
        } else {
            raw.try_into()
        };
        match decoded {
            Ok(known) => {
                let saved: Error = if borrowed {
                    Error::from(&known)
                } else {
                    known.into()
                };
                (true, saved)
            }
            Err(other) => (false, other),
        }
    }

    pub fn invocation_error(raw: Error, borrowed: bool) -> (bool, Option<u32>) {
        let invocation = InvokeError::from(raw);
        let decoded: Result<PriceError, InvokeError> = if borrowed {
            PriceError::try_from(&invocation)
        } else {
            invocation.try_into()
        };
        let known = decoded.is_ok();
        let saved = match decoded {
            Ok(kind) => {
                if borrowed {
                    InvokeError::from(&kind)
                } else {
                    InvokeError::from(kind)
                }
            }
            Err(other) => other,
        };
        match saved {
            InvokeError::Contract(code) => (known, Some(code)),
            InvokeError::Abort => (known, None),
        }
    }

    pub fn prefix(e: Env, n: u32, checked: bool) -> (Symbol, bool) {
        let alphabet = "_09AZaz_1234567890ABCDEFGHIJKLMNO";
        let name = &alphabet[..n as usize];
        let symbol = if checked {
            Symbol::try_from_val(&e, &name).unwrap()
        } else {
            Symbol::new(&e, name)
        };
        let object = symbol.to_val().is_object();
        (symbol, object)
    }

    pub fn ticket(e: Env, code: BytesN<4>) -> Symbol {
        let bytes = code.to_array();
        let text = core::str::from_utf8(&bytes).unwrap();
        Symbol::new(&e, text)
    }

    pub fn as_symbol(e: Env, kind: u32, raw: Val) -> Option<Symbol> {
        match kind {
            0 => Symbol::try_from_val(&e, &"approve").ok(),
            1 => Some(Symbol::from_val(&e, &"")),
            2 => {
                let name: Result<Symbol, ConversionError> = "Ab_cd9021".try_into_val(&e);
                name.ok()
            }
            3 => {
                let name: Symbol = "transfer_1".into_val(&e);
                Some(name)
            }
            4 => {
                let name: Result<Symbol, ConversionError> =
                    TryFromVal::try_from_val(&e, &"0123456789abcdef0123456789abcdef");
                name.ok()
            }
            5 => Symbol::try_from_val(&e, &"bad-name").ok(),
            6 => Symbol::try_from_val(&e, &"café").ok(),
            7 => Symbol::try_from_val(&e, &"0123456789abcdef0123456789abcdef0").ok(),
            _ => Symbol::try_from_val(&e, &raw).ok(),
        }
    }

    pub fn approval_tag(e: Env, malformed: bool) -> (Symbol, bool) {
        let invalid = "-authorize";
        let tag = if malformed {
            Symbol::new(&e, invalid)
        } else {
            Symbol::new(&e, "authorize")
        };
        let object = tag.to_val().is_object();
        (tag, object)
    }

    pub fn word_prefix(e: Env, price: u32, live: bool) -> (u32, bool, bool) {
        let words: [Val; 3] = (price, live).into_val(&e);
        let pair: (u32, bool) = FromVal::from_val(&e, &words);
        let empty: [Val; 0] = ().into_val(&e);
        let marker: Result<(), Error> = TryFromVal::try_from_val(&e, &empty);
        (pair.0, pair.1, words[2].is_void() && marker.is_ok())
    }

    pub fn row(e: Env, raw: Val, via_xdr: bool) -> (u32, u32, Option<Error>) {
        let decoded: Result<QuoteRow, Error> = if via_xdr {
            QuoteRow::from_xdr(&e, &raw.to_xdr(&e))
        } else {
            raw.try_into_val(&e)
        };
        classify(decoded)
    }

    pub fn word_row(e: Env, price: Val, live: Val, short: bool) -> (u32, u32, Option<Error>) {
        let decoded: Result<QuoteRow, Error> = if short {
            [price].try_into_val(&e)
        } else {
            [price, live, price].try_into_val(&e)
        };
        classify(decoded)
    }

    pub fn fetch_header(e: Env, target: Address, method: Symbol, args: Vec<Val>) -> u32 {
        let bytes = e.invoke_contract::<[u8; 4]>(&target, &method, args);
        u32::from_be_bytes(bytes)
    }

    pub fn demand(e: Env, ok: bool, code: u32) -> u32 {
        assert_with_error!(&e, ok, Error::from_contract_error(code + 1));
        code
    }

    pub fn reject(e: Env, ok: bool, code: u32) -> u32 {
        if !ok {
            panic_with_error!(&e, Error::from_contract_error(code));
        }
        code
    }

    pub fn limit(e: Env, n: u32) -> u32 {
        let error = PriceError::TooLarge;
        assert_with_error!(&e, n <= 10, error);
        n
    }
}

fn classify(row: Result<QuoteRow, Error>) -> (u32, u32, Option<Error>) {
    match row {
        Ok((quote, live)) => match quote {
            Ok(price) => (0, if live { price } else { 0 }, None),
            Err(PriceError::TooLarge) => (1, 3, None),
        },
        Err(reason) => (2, 0, Some(reason)),
    }
}
