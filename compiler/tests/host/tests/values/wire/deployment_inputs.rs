#![no_std]
use soroban_sdk::{
    contract, contractimpl,
    crypto::Hash,
    deploy::{Deployer, DeployerWithAddress},
    Address, Bytes, BytesN, ConstructorArgs, ContractExecutable, ContractExecutableRef,
    ConversionError, Env, Error, IntoVal, String, TryFromVal, Val, Vec,
};

// Record the actual argument and conversion order as decimal digits.
fn record(e: &Env, digit: u32) {
    let s = e.storage().instance();
    let last: u32 = s.get(&1u32).unwrap_or(0);
    s.set(&1u32, &(last * 10 + digit));
}

struct Key(BytesN<32>);
impl IntoVal<Env, BytesN<32>> for Key {
    fn into_val(&self, e: &Env) -> BytesN<32> {
        record(e, 3);
        self.0.clone()
    }
}

struct Payload(Bytes);
impl TryFromVal<Env, Payload> for Bytes {
    type Error = ConversionError;
    fn try_from_val(e: &Env, data: &Payload) -> Result<Self, Self::Error> {
        record(e, 6);
        Ok(data.0.clone())
    }
}

struct Ticket(u32);
impl ConstructorArgs for Ticket {}
impl IntoVal<Env, Vec<Val>> for Ticket {
    fn into_val(&self, e: &Env) -> Vec<Val> {
        record(e, 4);
        (self.0,).into_val(e)
    }
}

// In Wasm, the SDK's current-address lookup allocates one relative
// object handle between evaluating this argument and calling IntoVal.
struct Observed(BytesN<32>);
impl IntoVal<Env, BytesN<32>> for Observed {
    fn into_val(&self, e: &Env) -> BytesN<32> {
        let after = (Bytes::new(e).to_val().get_payload() >> 32) as u32;
        let before: u32 = e.storage().instance().get(&2u32).unwrap();
        e.storage().instance().set(&2u32, &(after - before));
        self.0.clone()
    }
}

fn predict<S: IntoVal<Env, BytesN<32>>>(e: &Env, s: S) -> Address {
    let target = Deployer::with_current_contract(&e.deployer(), s);
    DeployerWithAddress::deployed_address(&target)
}

fn digest(e: &Env, msg: &Bytes, first: bool) -> Hash<32> {
    if first {
        return e.crypto().sha256(msg);
    }
    e.crypto().keccak256(msg)
}

#[contract]
pub struct Factory;

#[contractimpl]
impl Factory {
    pub fn hashes(e: Env, msg: Bytes) -> (BytesN<32>, BytesN<32>, u32, Address) {
        let mut a: Hash<32> = digest(&e, &msg, true);
        let x = <Hash<32> as IntoVal<Env, BytesN<32>>>::into_val(&a, &e);
        a = digest(&e, &msg, false);
        let y = BytesN::from(a.clone());
        let n = BytesN::<32>::len(&x);
        let address = predict::<Hash<32>>(&e, a);
        (x, y, n, address)
    }

    pub fn ids(e: Env, salt: BytesN<32>) -> (Address, Address, u32) {
        e.storage().instance().set(&1u32, &0u32);
        let first = predict(&e, {
            record(&e, 1);
            Key(salt.clone())
        });
        let second = e.deployer().with_address(
            {
                record(&e, 4);
                e.current_contract_address()
            },
            {
                record(&e, 5);
                Key(salt)
            },
        );
        let second_id = second.deployed_address();
        let order: u32 = e.storage().instance().get(&1u32).unwrap();
        (first, second_id, order)
    }

    pub fn gap(e: Env, salt: BytesN<32>) -> u32 {
        let source = Observed(salt);
        let target = e.deployer().with_current_contract({
            let before = (Bytes::new(&e).to_val().get_payload() >> 32) as u32;
            e.storage().instance().set(&2u32, &before);
            source
        });
        let _ = target.deployed_address();
        e.storage().instance().get(&2u32).unwrap()
    }

    pub fn raw(e: Env, word: Val) -> Address {
        e.storage().instance().set(&3u32, &true);
        e.deployer().with_current_contract(word).deployed_address()
    }

    pub fn assets(e: Env, asset: Bytes) -> (Address, Address, Address) {
        let d = e.deployer();
        let buf = [0u8, 0, 0, 0, 7];
        let slice: &[u8] = &buf[..4];
        let a = d.with_stellar_asset(slice).deployed_address();
        let b = d.with_stellar_asset("\0\0\0\0").deployed_address();
        let c = Deployer::with_stellar_asset(&d, Payload(asset)).deployed_address();
        (a, b, c)
    }

    pub fn publish(e: Env, code: Bytes) -> BytesN<32> {
        Deployer::upload_contract_wasm(&e.deployer(), Payload(code))
    }

    pub fn install(
        e: Env,
        salt: BytesN<32>,
        hash: BytesN<32>,
        n: u32,
        marked: bool,
    ) -> (Address, u32) {
        let target = e.deployer().with_current_contract(salt);
        e.storage().instance().set(&1u32, &0u32);
        let child = if marked {
            DeployerWithAddress::deploy_v2(
                &target,
                {
                    record(&e, 1);
                    Key(hash)
                },
                {
                    record(&e, 2);
                    Ticket(n)
                },
            )
        } else {
            target.deploy_v2(
                {
                    record(&e, 1);
                    Key(hash)
                },
                ({
                    record(&e, 2);
                    n
                },),
            )
        };
        let order: u32 = e.storage().instance().get(&1u32).unwrap();
        (child, order)
    }

    pub fn external(
        e: Env,
        salt: BytesN<32>,
        hash: BytesN<32>,
        n: u32,
        marked: bool,
    ) -> (Address, u32) {
        let tag = String::from_str(&e, "inputs");
        e.executable_refs().set(&tag, &hash);
        let target = e.deployer().with_current_contract(salt);
        e.storage().instance().set(&1u32, &0u32);
        let descriptor = ContractExecutable::ExternalRef(ContractExecutableRef {
            owner: {
                record(&e, 1);
                e.current_contract_address()
            },
            tag,
        });
        let child = if marked {
            target.deploy_contract(descriptor, {
                record(&e, 2);
                Ticket(n)
            })
        } else {
            target.deploy_contract(
                descriptor,
                ({
                    record(&e, 2);
                    n
                },),
            )
        };
        let order: u32 = e.storage().instance().get(&1u32).unwrap();
        (child, order)
    }

    pub fn reject(e: Env, salt: BytesN<32>, bad: Val, early: bool) -> Address {
        e.storage().instance().set(&3u32, &true);
        let target = e.deployer().with_current_contract(salt);
        target.deploy_v2(
            {
                if early {
                    e.panic_with_error(Error::from_contract_error(7));
                }
                bad
            },
            ({
                if !early {
                    e.panic_with_error(Error::from_contract_error(9));
                }
                0u32
            },),
        )
    }

    pub fn legacy(e: Env, salt: BytesN<32>, hash: BytesN<32>) -> Address {
        e.deployer().with_current_contract(salt).deploy(Key(hash))
    }

    pub fn replace(e: Env, hash: BytesN<32>) {
        e.storage().instance().set(&1u32, &0u32);
        Deployer::update_current_contract_wasm(&e.deployer(), Key(hash));
    }
}
