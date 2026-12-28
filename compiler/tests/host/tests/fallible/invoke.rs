use soroban_sdk::{contract, contractclient, contractimpl, Address, Env, InvokeError};

#[contractclient(name = "Desk")]
pub trait Pricing {
    fn preview(e: Env, amount: u32) -> Result<u32, InvokeError>;
    // The actual service returns u64. A successful reservation commits
    // even though this older client's u32 conversion fails.
    fn reserve(e: Env, amount: u32) -> Result<u32, InvokeError>;
    fn retired(e: Env) -> Result<u32, InvokeError>;
}

#[contract]
pub struct Gateway;

#[contractimpl]
impl Gateway {
    pub fn preview(e: Env, to: Address, amount: u32) -> u32 {
        Desk::new(&e, &to).preview(&amount)
    }

    pub fn probe(e: Env, to: Address, amount: u32) -> u32 {
        let desk = Desk::new(&e, &to);
        Desk::try_preview(&desk, &amount).unwrap().unwrap()
    }

    pub fn reserve(e: Env, to: Address, amount: u32) -> (u32, u32) {
        match Desk::new(&e, &to).try_reserve(&amount) {
            Ok(Ok(value)) => (0, value),
            Ok(Err(_)) => (1, 0),
            Err(Ok(InvokeError::Contract(code))) => (2, code),
            Err(Ok(InvokeError::Abort)) => (3, 0),
            Err(Err(_)) => (4, 0),
        }
    }

    pub fn retired(e: Env, to: Address) -> bool {
        matches!(
            Desk::new(&e, &to).try_retired(),
            Err(Ok(InvokeError::Abort))
        )
    }
}
