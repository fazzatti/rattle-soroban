use soroban_sdk::{
    contract, contractclient, contractimpl, xdr::ScErrorType, Address, Env, Error, InvokeError,
    Map, Vec,
};

#[contractclient(name = "Store")]
pub trait Lookup {
    fn read(e: Env, key: [u8; 4]) -> Result<[u8; 4], InvokeError>;
    fn group(
        e: Env,
        maybe: Option<[u8; 4]>,
        code: Result<[u8; 4], Error>,
        label: (u32, [u8; 4]),
        rows: Map<u32, Vec<[u8; 4]>>,
    ) -> Vec<[u8; 4]>;
}

#[contract]
pub struct ByteGateway;

#[contractimpl]
impl ByteGateway {
    pub fn grouped(e: Env, to: Address, key: u32, take: bool) -> (u32, u32, u32, u32) {
        let store = Store::new(&e, &to);
        let bytes = key.to_be_bytes();
        let maybe = if take { Some(bytes) } else { None };
        let code: Result<[u8; 4], Error> = if take {
            Ok([1u8, 2, 3, 4])
        } else {
            Err(Error::from_contract_error(91))
        };
        let mut rows = Map::<u32, Vec<[u8; 4]>>::new(&e);
        rows.set(8, Vec::from_array(&e, [[4u8, 3, 2, 1]]));
        let label = (8u32, [7u8; 4]);
        let out = if take {
            store.group(&maybe, &code, &label, &rows)
        } else {
            store
                .try_group(&maybe, &code, &label, &rows)
                .unwrap()
                .unwrap()
        };
        (
            u32::from_be_bytes(out.get_unchecked(0)),
            u32::from_be_bytes(out.get_unchecked(1)),
            u32::from_be_bytes(out.get_unchecked(2)),
            u32::from_be_bytes(out.get_unchecked(3)),
        )
    }

    pub fn load(e: Env, to: Address, key: u32) -> u32 {
        let store = Store::new(&e, &to);
        u32::from_be_bytes(Store::read(&store, &key.to_be_bytes()))
    }

    pub fn checked(e: Env, to: Address, key: u32) -> (u32, u32) {
        let bytes = key.to_be_bytes();
        match Store::new(&e, &to).try_read(&bytes) {
            Ok(Ok(word)) => (0, u32::from_be_bytes(word)),
            Ok(Err(err)) if err.is_type(ScErrorType::Value) => (1, err.get_code()),
            Err(Ok(InvokeError::Contract(code))) => (2, code),
            _ => (3, 0),
        }
    }
}
