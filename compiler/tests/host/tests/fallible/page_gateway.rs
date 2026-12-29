#![cfg_attr(not(test), no_std)]

// The callee only sees SDK values. The fixed arrays belong to the
// caller's Rust codecs, never to the public contract specification.
use soroban_sdk::{
    contract, contractimpl, symbol_short, vec, xdr::ScErrorType, Address, ConversionError, Env,
    Error, FromVal, IntoVal, InvokeError, Map, Val, Vec,
};

type Word = [u8; 4];
type Rows = Vec<Word>;

#[contract]
pub struct PageGateway;

#[contractimpl]
impl PageGateway {
    pub fn first(e: Env, to: Address, key: u32) -> u32 {
        let args = vec![&e, key.into_val(&e)];
        let rows = e.invoke_contract::<Rows>(&to, &symbol_short!("pages"), args);
        u32::from_be_bytes(rows.get_unchecked(0))
    }

    pub fn count(e: Env, to: Address, key: u32) -> u32 {
        let args = vec![&e, key.into_val(&e)];
        let rows: Rows = e.invoke_contract(&to, &symbol_short!("pages"), args);
        rows.len()
    }

    pub fn checked(e: Env, to: Address, key: u32) -> (u32, u32) {
        let args = vec![&e, key.into_val(&e)];
        let reply: Result<Result<Rows, ConversionError>, Result<InvokeError, InvokeError>> =
            e.try_invoke_contract(&to, &symbol_short!("pages"), args);
        match reply {
            Ok(Ok(rows)) => match rows.try_get(0) {
                Ok(Some(word)) => (0, u32::from_be_bytes(word)),
                Ok(None) => (1, 0),
                Err(err) if err.is_type(ScErrorType::Value) => (2, err.get_code()),
                Err(_) => (5, 0),
            },
            Ok(Err(_)) => (3, 0),
            Err(Ok(InvokeError::Contract(code))) => (4, code),
            _ => (5, 0),
        }
    }

    pub fn label(e: Env, to: Address, key: u32) -> (u32, u32) {
        let args = vec![&e, key.into_val(&e)];
        let reply =
            e.try_invoke_contract::<Option<(u32, Word)>, Error>(&to, &symbol_short!("label"), args);
        match reply {
            Ok(Ok(Some(pair))) => (pair.0, u32::from_be_bytes(pair.1)),
            Ok(Ok(None)) => (1, 0),
            Ok(Err(err)) if err.is_type(ScErrorType::Value) => (2, err.get_code()),
            Err(Ok(err)) => (3, err.get_code()),
            _ => (4, 0),
        }
    }

    pub fn sparse(e: Env, n: u32) -> (Val, Val, Val, Val, bool, u32) {
        let bytes = n.to_be_bytes();
        let label: Option<(u32, Word)> = Some((12, bytes));
        let raw: Val = label.into_val(&e);
        let decoded: Option<(u32, Word)> = FromVal::from_val(&e, &raw);
        let mut labels = Vec::<Option<(u32, Word)>>::new(&e);
        labels.push_back(decoded);
        labels.push_back(None);
        let mut pages = Map::<u32, Option<Rows>>::new(&e);
        pages.set(5, Some(Rows::from_array(&e, [bytes])));
        pages.set(6, None);
        let err = Error::from_contract_error(81);
        let mut pending = Vec::<Option<Result<Word, Error>>>::new(&e);
        pending.push_back(Some(Ok(bytes)));
        pending.push_back(Some(Err(err)));
        pending.push_back(None);
        let mut finished = Map::<u32, Result<Option<Word>, Error>>::new(&e);
        finished.set(5, Ok(Some(bytes)));
        finished.set(6, Ok(None));
        finished.set(7, Err(err));
        let empty = finished.try_get(6).unwrap().unwrap().unwrap().is_none()
            && pages.get(6).unwrap().is_none()
            && pages.get(7).is_none();
        let code = pending.try_get(1).unwrap().unwrap().unwrap().unwrap_err();
        (
            labels.to_val(),
            pages.to_val(),
            pending.to_val(),
            finished.to_val(),
            empty,
            code.get_code(),
        )
    }
}
