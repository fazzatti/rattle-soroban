#![no_std]

use soroban_sdk::{
    contract, contractimpl,
    unwrap::{UnwrapInfallible, UnwrapOptimized},
    Address, Bytes, BytesN, ConstructorArgs, ContractExecutable, ContractExecutableRef,
    ConversionError, Env, Error, IntoVal, String, Topics, TryFromVal, Val, Vec,
};

// The same wire type can have two independent opt-in uses. The second
// element observes the data expression evaluated before publication.
struct Pair(u32);

impl Topics for Pair {}
impl ConstructorArgs for Pair {}

impl IntoVal<Env, Vec<Val>> for Pair {
    fn into_val(&self, env: &Env) -> Vec<Val> {
        let generation: u32 = env.storage().instance().get(&4u32).unwrap_or(0);
        env.storage().instance().set(&4u32, &(generation + 1));
        (self.0, generation).into_val(env)
    }
}

// A later tuple field can change what this conversion sees. The decoder
// deliberately rejects every word. Forwarding a typed SDK vector must
// therefore reuse its existing words without decoding them.
struct Watch(u32);

impl IntoVal<Env, Val> for Watch {
    fn into_val(&self, e: &Env) -> Val {
        if self.0 == 0 {
            e.panic_with_error(Error::from_contract_error(7));
        }
        let s = e.storage().instance();
        let prior: u32 = s.get(&1u32).unwrap();
        let seen: u32 = s.get(&2u32).unwrap_or(0);
        s.set(&2u32, &(seen + 1));
        (self.0 + prior).into_val(e)
    }
}

impl TryFromVal<Env, Val> for Watch {
    type Error = ConversionError;

    fn try_from_val(_e: &Env, _raw: &Val) -> Result<Self, Self::Error> {
        Err(ConversionError)
    }
}

struct Delayed(u32);

impl ConstructorArgs for Delayed {}

impl IntoVal<Env, Vec<Val>> for Delayed {
    fn into_val(&self, e: &Env) -> Vec<Val> {
        let after = Bytes::new(e).to_val().get_payload();
        let before: u64 = e.storage().instance().get(&8u32).unwrap();
        let distance = ((after - before) >> 32) as u32;
        (distance, self.0).into_val(e)
    }
}

struct Ready(u32);

impl UnwrapInfallible for Ready {
    type Output = u32;
    fn unwrap_infallible(self) -> Self::Output {
        self.0
    }
}

impl UnwrapOptimized for Ready {
    type Output = u32;
    fn unwrap_optimized(self) -> Self::Output {
        self.0.saturating_add(1)
    }

    fn expect_optimized(self, msg: &'static str) -> Self::Output {
        self.0.saturating_add(msg.len() as u32)
    }
}

#[contract]
pub struct Registry;

#[contractimpl]
impl Registry {
    pub fn post(e: Env, n: u32) -> u32 {
        e.events().publish(Pair(n), {
            e.storage().instance().set(&4u32, &31u32);
            n
        });
        e.storage().instance().get(&4u32).unwrap()
    }

    pub fn install(e: Env, wasm: BytesN<32>, salt: BytesN<32>, n: u32) -> Address {
        e.deployer()
            .with_current_contract(salt)
            .deploy_v2(wasm, Pair(n))
    }

    pub fn fields(e: Env, n: u32, vector: bool) -> u32 {
        let s = e.storage().instance();
        s.set(&1u32, &0u32);
        s.set(&2u32, &0u32);
        if vector {
            let topics = Vec::<Watch>::from_array(&e, [Watch(3)]);
            s.set(&1u32, &99u32);
            e.events().publish(topics, n);
        } else {
            e.events().publish(
                (Watch(1), {
                    s.set(&1u32, &7u32);
                    n
                }),
                n,
            );
        }
        s.get(&2u32).unwrap()
    }

    pub fn reject(e: Env, late: bool) {
        e.storage().instance().set(&9u32, &true);
        e.events().publish(
            (Watch(0), {
                if late {
                    e.panic_with_error(Error::from_contract_error(9));
                }
                2u32
            }),
            late,
        );
    }

    // Whichever source expression fails first wins. The host must never
    // receive the intentionally missing Wasm hash, even on the last path.
    pub fn refuse(e: Env, missing: BytesN<32>, stage: u32) -> Address {
        e.storage().instance().set(&9u32, &true);
        let d = e.deployer().with_current_contract(missing.clone());
        d.deploy_v2(
            {
                if stage == 0 {
                    e.panic_with_error(Error::from_contract_error(11));
                }
                missing
            },
            (Watch(0), {
                if stage < 2 {
                    e.panic_with_error(Error::from_contract_error(9));
                }
                2u32
            }),
        )
    }

    pub fn staged(e: Env, wasm: BytesN<32>, salt: BytesN<32>, n: u32, mode: u32) -> Address {
        let s = e.storage().instance();
        s.set(&1u32, &0u32);
        s.set(&2u32, &0u32);
        let d = e.deployer().with_current_contract(salt);
        let address = if mode == 0 {
            d.deploy_v2::<(Watch, u32)>(
                wasm,
                (Watch(1), {
                    s.set(&1u32, &7u32);
                    n
                }),
            )
        } else if mode == 1 {
            let pair = (Watch(1), {
                s.set(&1u32, &7u32);
                n
            });
            d.deploy_v2(wasm, pair)
        } else if mode == 2 {
            let values = Vec::<Watch>::from_array(&e, [Watch(1), Watch(n)]);
            d.deploy_v2(wasm, values)
        } else {
            let code = ContractExecutable::Wasm(wasm);
            d.deploy_contract(
                code,
                (Watch(1), {
                    s.set(&1u32, &7u32);
                    n
                }),
            )
        };
        let expected = if mode == 2 { 2u32 } else { 1u32 };
        assert!(s.get::<_, u32>(&2u32).unwrap() == expected);
        address
    }

    pub fn tagged(e: Env, wasm: BytesN<32>, salt: BytesN<32>, n: u32) -> Address {
        let tag = String::from_str(&e, "args");
        e.executable_refs().set(&tag, &wasm);
        let owner = e.current_contract_address();
        let d = e.deployer().with_current_contract(salt);
        let marker = Delayed(n);
        d.deploy_contract(
            ContractExecutable::ExternalRef(ContractExecutableRef { owner, tag }),
            {
                let before = Bytes::new(&e).to_val().get_payload();
                e.storage().instance().set(&8u32, &before);
                marker
            },
        )
    }

    pub fn take(n: u32) -> (u32, u32, u32, u32, u32) {
        let ticket = Ready(n);
        let record = Ready(n);
        let item = Ready(n);
        let x = ticket.unwrap_optimized();
        let y = record.expect_optimized("ride");
        let z = item.unwrap_infallible();
        let w = <Ready as UnwrapOptimized>::expect_optimized(Ready(n), "gate 42");
        let original = UnwrapOptimized::unwrap_optimized(Some(n));
        (x, y, z, w, original)
    }
}
