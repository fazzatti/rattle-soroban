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

pub mod scores {
    use super::Status;
    use soroban_sdk::{contractargs, contractclient, Env};

    #[contractargs(name = "ScoreArgs")]
    #[contractclient(name = "ScoreClient")]
    pub trait Queries {
        fn cached(e: &Env, fallback: u32) -> u32;
    }

    #[contractargs(name = "ScoreArgs", impl_only = true)]
    #[contractclient(name = "ScoreClient", impl_only = true)]
    pub trait Scores {
        fn attempt(e: Env, yes: bool) -> Result<u32, Status>;
    }
}

pub use scores::{ScoreArgs, ScoreClient, Scores};

type Reader<'a> = ScoreClient<'a>;

#[contractclient(name = "OtherClient")]
pub trait Other {
    fn attempt(e: Env, yes: bool) -> Result<u32, OldStatus>;
}

pub type Reply = Result<u32, OldStatus>;

#[contractclient(name = "ReplyClient")]
pub trait Reports {
    fn attempt(e: Env, yes: bool) -> Reply;
}

#[contractclient(name = "WideClient")]
pub trait Wide {
    fn attempt(e: Env, yes: bool) -> u64;
}

#[contract]
pub struct Relay;

#[contractimpl]
impl Relay {
    pub fn checkpoint(e: Env, target: Address, yes: bool, fallback: u32) -> (u32, u32) {
        let client = ScoreClient::new(&e, &target);
        let (enabled,) = ScoreArgs::attempt(&yes);
        let outcome = match client.try_attempt(enabled) {
            Ok(Ok(n)) => n,
            Err(Ok(Status::Paused)) => 0,
            _ => u32::MAX,
        };
        (outcome, client.cached(&fallback))
    }

    pub fn qualified(e: Env, target: Address, yes: bool, fallback: u32) -> (u32, u32, u32) {
        let mut trace = 0u32;
        let client: Reader<'_> = ScoreClient::new(&e, &{
            trace += 1;
            target.clone()
        });
        let status = match Reader::try_attempt(&client, &{
            trace = trace * 10 + 2;
            yes
        }) {
            Ok(Ok(n)) => n,
            Ok(Err(_)) => 21,
            Err(Ok(Status::Paused)) => 22,
            Err(Err(InvokeError::Abort)) => 23,
            Err(Err(InvokeError::Contract(code))) => code,
        };
        let cached = ScoreClient::try_cached(
            &Reader::new(&e, &{
                trace = trace * 10 + 3;
                target
            }),
            &{
                trace = trace * 10 + 4;
                fallback
            },
        );
        let value = match cached {
            Ok(Ok(n)) => n,
            _ => u32::MAX,
        };
        (status, value, trace)
    }

    pub fn route(e: Env, from: Address, to: Address) -> (Address, Address, u32) {
        let mut client = ScoreClient::new(&e, &from);
        let original = client.address.clone();
        client.address = to;
        let score = client.attempt(&true);
        (original, client.address, score)
    }

    pub fn remember(e: Env, target: Address) -> u32 {
        let client = ScoreClient::new(&e, &target);
        client.address.require_auth();
        let height = client.env.ledger().sequence();
        client
            .env
            .storage()
            .instance()
            .set(&client.address, &height);
        height
    }

    pub fn inline(e: Env, target: Address) -> (u32, Address, u32) {
        let mut count = 0u32;
        let ledger = ScoreClient::new(&e, &{
            count += 1;
            target.clone()
        })
        .env
        .ledger();
        let address = ScoreClient::new(&e, &{
            count += 1;
            target
        })
        .address;
        (ledger.sequence(), address, count)
    }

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

    pub fn alias_status(e: Env, target: Address) -> bool {
        matches!(
            ReplyClient::new(&e, &target).try_attempt(&false),
            Err(Ok(_))
        )
    }
}
