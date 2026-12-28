use soroban_sdk::{
    contract, contractclient, contractimpl, symbol_short, vec, xdr::ScErrorType, Address, Env,
    IntoVal, InvokeError,
};

#[contractclient(name = "OptionalStore")]
pub trait Lookup {
    fn read(e: Env, key: [u8; 4]) -> Result<Option<[u8; 4]>, InvokeError>;
}

fn number(word: [u8; 4]) -> u32 {
    u32::from_be_bytes(word)
}

#[contract]
pub struct OptionalGateway;

#[contractimpl]
impl OptionalGateway {
    pub fn load(e: Env, to: Address, key: u32, dynamic: bool) -> Option<u32> {
        let data = key.to_be_bytes();
        let reply = if dynamic {
            let args = vec![&e, data.into_val(&e)];
            e.invoke_contract::<Option<[u8; 4]>>(&to, &symbol_short!("read"), args)
        } else {
            OptionalStore::new(&e, &to).read(&data)
        };
        reply.map(number)
    }

    pub fn checked(e: Env, to: Address, key: u32, dynamic: bool) -> (u32, u32) {
        let data = key.to_be_bytes();
        let reply = if dynamic {
            let args = vec![&e, data.into_val(&e)];
            e.try_invoke_contract::<Option<[u8; 4]>, InvokeError>(&to, &symbol_short!("read"), args)
        } else {
            OptionalStore::new(&e, &to).try_read(&data)
        };
        match reply {
            Ok(Ok(Some(word))) => (0, number(word)),
            Ok(Ok(None)) => (1, 0),
            Ok(Err(err)) if err.is_type(ScErrorType::Value) => (2, err.get_code()),
            Err(Ok(InvokeError::Contract(code))) => (3, code),
            _ => (4, 0),
        }
    }
}
