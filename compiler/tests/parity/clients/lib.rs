#![no_std]
use soroban_sdk::{
    contract, contractclient, contracterror, contractimpl, Address, Env, InvokeError, Symbol, Val,
    Vec,
};

#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum Status {
    Paused = 4,
}

#[contracterror]
#[derive(Copy, Clone)]
#[repr(u32)]
pub enum OldStatus {
    Retired = 7,
}

#[contractclient(name = "ScoreClient")]
pub trait Scores {
    fn attempt(e: Env, yes: bool) -> Result<u32, Status>;
}

#[contractclient(name = "OtherClient")]
pub trait Other {
    fn attempt(e: Env, yes: bool) -> Result<u32, OldStatus>;
}

#[contractclient(name = "WideClient")]
pub trait Wide {
    fn attempt(e: Env, yes: bool) -> u64;
}

#[contract]
pub struct Relay;

#[contractimpl]
impl Relay {
    pub fn plain(e: Env, target: Address, yes: bool) -> u32 {
        ScoreClient::new(&e, &target).attempt(&yes)
    }

    pub fn classify(e: Env, target: Address, yes: bool) -> u32 {
        let client = ScoreClient::new(&e, &target);
        match client.try_attempt(&yes) {
            Ok(Ok(n)) => n,
            Ok(Err(_)) => 21,
            Err(Ok(Status::Paused)) => 22,
            Err(Err(InvokeError::Abort)) => 23,
            Err(Err(InvokeError::Contract(code))) => code,
        }
    }

    pub fn unknown(e: Env, target: Address) -> u32 {
        match OtherClient::new(&e, &target).try_attempt(&false) {
            Err(Err(InvokeError::Contract(code))) => code,
            Err(Err(InvokeError::Abort)) => 41,
            _ => 42,
        }
    }

    pub fn convert(e: Env, target: Address, yes: bool) -> u32 {
        match WideClient::new(&e, &target).try_attempt(&yes) {
            Ok(Ok(_)) => 31,
            Ok(Err(_)) => 32,
            Err(Ok(_)) => 33,
            Err(Err(_)) => 34,
        }
    }

    pub fn dynamic(e: Env, target: Address, method: Symbol, args: Vec<Val>) -> bool {
        matches!(
            e.try_invoke_contract::<u32, Status>(&target, &method, args),
            Err(Ok(Status::Paused))
        )
    }

    pub fn nested(v: Option<bool>) -> u32 {
        match v {
            Some(true) => 1,
            Some(false) => 2,
            None => 3,
        }
    }
}
