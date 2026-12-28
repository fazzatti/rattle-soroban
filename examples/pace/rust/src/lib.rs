#![no_std]

use core::num::NonZeroU32;
use soroban_sdk::{Address, Env, contract, contracterror, contractevent, contractimpl};

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum PaceError {
    ZeroTime = 1,
    NoImprovement = 2,
}

#[contractevent(topics = ["best"], data_format = "single-value")]
pub struct Improved {
    #[topic]
    pub runner: Address,
    pub millis: u32,
}

#[contract]
pub struct Pace;

#[contractimpl]
impl Pace {
    /// Return the middle value, counting repeated lap times separately.
    pub fn middle(a: u32, b: u32, c: u32, d: u32, e: u32) -> u32 {
        lap_rank::middle([a, b, c, d, e]).unwrap()
    }

    /// Save five nonzero laps only if their median is a new personal best.
    pub fn record(
        env: Env,
        runner: Address,
        a: u32,
        b: u32,
        c: u32,
        d: u32,
        e: u32,
    ) -> Result<u32, PaceError> {
        runner.require_auth();
        let laps = [a, b, c, d, e].map(NonZeroU32::new);
        if laps.iter().any(Option::is_none) {
            return Err(PaceError::ZeroTime);
        }
        let millis = lap_rank::middle(laps.map(Option::unwrap)).unwrap().get();
        let store = env.storage().persistent();
        if let Some(best) = store.get::<_, u32>(&runner)
            && best <= millis
        {
            return Err(PaceError::NoImprovement);
        }
        store.set(&runner, &millis);
        Improved { runner, millis }.publish(&env);
        Ok(millis)
    }

    /// Read the runner's fastest recorded five-lap median, in milliseconds.
    pub fn best(env: Env, runner: Address) -> Option<u32> {
        env.storage().persistent().get(&runner)
    }
}
