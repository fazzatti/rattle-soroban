use soroban_sdk::{
    contract, contractimpl, ConversionError, Env, Error, IntoVal, TryIntoVal, Val, Vec,
};

#[contract]
pub struct TupleArgs;

#[contractimpl]
impl TupleArgs {
    pub fn literal(e: Env, n: u32, end: u32) -> Vec<Val> {
        let data = n.to_be_bytes();
        let label: &str = "é";
        let mut order = 0u32;
        (
            order,
            {
                e.storage().instance().set(&1u32, &n);
                order += 1;
                data
            },
            &data[..{
                order = order * 10 + 2;
                end as usize
            }],
            label,
            order,
        )
            .into_val(&e)
    }

    pub fn named(e: Env, n: u32, end: u32) -> Vec<Val> {
        let data = n.to_be_bytes();
        let fields = (0u32, data, &data[..end as usize], "é", 12u32);
        fields.into_val(&e)
    }

    pub fn raw(e: Env, n: u32, end: u32) -> Val {
        let data = n.to_be_bytes();
        (0u32, data, &data[..end as usize], "é", 12u32).into_val(&e)
    }

    pub fn checked(e: Env, n: u32, end: u32) -> (Vec<Val>, Val) {
        let data = n.to_be_bytes();
        let fields = (0u32, data, &data[..end as usize], "é", 12u32);
        let args: Result<Vec<Val>, ConversionError> = fields.try_into_val(&e);
        let raw: Result<Val, Error> = fields.try_into_val(&e);
        (args.unwrap(), raw.unwrap())
    }
}
