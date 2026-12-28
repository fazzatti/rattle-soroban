use soroban_sdk::{
    contract, contractimpl, vec,
    xdr::{ScErrorCode, ScErrorType},
    ConversionError, Env, Error, FromVal, Map, TryFromVal, Val, Vec,
};

fn decode(e: &Env, raw: Val) -> Result<u32, ConversionError> {
    let n = u32::try_from_val(e, &raw)?;
    Ok(n.wrapping_add(1))
}

fn normalized(marker: ConversionError) -> bool {
    Error::from(marker)
        == Error::from_type_and_code(ScErrorType::Value, ScErrorCode::UnexpectedType)
}

#[contract]
pub struct Recovery;

#[contractimpl]
impl Recovery {
    pub fn inspect(e: Env, raw: Val, prices: Map<u32, u64>) -> (bool, bool, bool, bool, u32, u32) {
        let words = vec![&e, raw, Val::from_u32(13).to_val()];
        let mut items = Vec::<u32>::from_val(&e, &&words);
        let converted = decode(&e, raw).unwrap_err();
        let bad = match items.try_pop_front() {
            Err(reason) => normalized(reason),
            Ok(_) => false,
        };
        let mut it = items.try_iter();
        let first = it.next().unwrap().unwrap_err();
        let last = it.next().unwrap().unwrap();
        // A u64 conversion on its own returns SDK Error. MapTryIter
        // instead converts either failing coordinate to ConversionError.
        let price = prices.try_iter().next_back().unwrap().unwrap_err();
        (
            normalized(converted),
            bad,
            normalized(first),
            normalized(price),
            items.len(),
            last,
        )
    }

    pub fn remember(e: Env, items: Vec<u32>, mark: u32) -> Result<u32, Error> {
        e.storage().instance().set(&5u32, &mark);
        let first = items.try_get(0)?;
        Ok(first.unwrap_or(17))
    }

    pub fn saved(e: Env) -> u32 {
        e.storage().instance().get(&5u32).unwrap_or(0)
    }
}
