use soroban_sdk::{
    contract, contractimpl, xdr::ToXdr, Bytes, Env, Error, FromVal, IntoVal, TryIntoVal, Val,
};

#[contract]
pub struct OptionalInputs;

#[contractimpl]
impl OptionalInputs {
    pub fn encode(e: Env, n: u32, end: u32, present: bool) -> (Val, Val, Bytes) {
        let data = n.to_be_bytes();
        if present {
            let label = Some("é");
            let window = Some(&data[..end as usize]);
            let encoded: Result<Val, Error> = window.try_into_val(&e);
            let packet = Some(("é", -7i32, 7u32, &data[..end as usize]));
            (label.into_val(&e), encoded.unwrap(), packet.to_xdr(&e))
        } else {
            let label: Option<&str> = None;
            let window = None::<&[u8]>;
            (
                label.into_val(&e),
                Val::from_val(&e, &window),
                None::<(&str, i32, u32, &[u8])>.to_xdr(&e),
            )
        }
    }

    pub fn write(e: Env, n: u32, end: u32, present: bool) -> (Bytes, Bytes) {
        let data = n.to_be_bytes();
        let store = e.storage().instance();
        if present {
            let label = Some::<&str>("");
            store.set(&1u32, &label);
            let window: Option<&[u8]> = Some(&data[..end as usize]);
            store.set(&2u32, &window);
            (label.to_xdr(&e), window.to_xdr(&e))
        } else {
            let label: Option<&str> = None;
            let window: Option<&[u8]> = None;
            store.set(&1u32, &label);
            store.set(&2u32, &window);
            (label.to_xdr(&e), window.to_xdr(&e))
        }
    }
}
