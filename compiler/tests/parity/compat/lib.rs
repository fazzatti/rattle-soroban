#![no_std]
use core::fmt::Debug;
use soroban_sdk::crypto::{bls12_381 as old, bn254, BnScalar};
use soroban_sdk::unwrap::{UnwrapInfallible, UnwrapOptimized};
use soroban_sdk::{
    contract, contractimpl, symbol_short, Address, Bytes, BytesN, Env, Error, IntoVal, Map, String,
    Symbol, TryFromVal, Val, Vec,
};
use soroban_sdk::{data::Data, U256};

fn read<K, V>(s: &soroban_sdk::storage::Persistent, key: &K) -> Option<V>
where
    K: IntoVal<Env, Val>,
    V: TryFromVal<Env, Val>,
    V::Error: Debug,
{
    s.get(key)
}

#[contract]
pub struct Compatibility;

#[contractimpl]
impl Compatibility {
    pub fn has_entry(e: Env, k: u32) -> bool {
        let storage: Data = e.storage();
        Data::persistent(&storage).has(&k)
    }

    pub fn short_code(n: u32) -> Symbol {
        let bytes = n.to_be_bytes();
        let word = str::from_utf8(&bytes).unwrap();
        Symbol::short(word)
    }

    pub fn short_prefix(n: u32) -> Symbol {
        let text = "A_0zBC789D";
        Symbol::short(&text[..n as usize])
    }

    pub fn old_shapes(
        a: BytesN<48>,
        b: BytesN<96>,
        c: BytesN<192>,
        n: U256,
    ) -> (BytesN<48>, BytesN<96>, BytesN<96>, BytesN<192>, U256, U256) {
        let first = old::Fp::from_bytes(a);
        let second = old::Fp2::from_bytes(b.clone());
        let point = old::G1Affine::from_bytes(b);
        let other = old::G2Affine::from_bytes(c);
        let left = old::Fr::from_u256(n.clone());
        let right: BnScalar = bn254::Fr::from_u256(n);
        (
            first.to_bytes(),
            second.to_bytes(),
            point.to_bytes(),
            other.to_bytes(),
            left.to_u256(),
            right.to_u256(),
        )
    }

    pub fn qualified(e: Env, n: u32, raw: Val) -> (u32, u32, bool, u32) {
        let mut xs = Vec::<u32>::from_array::<2>(&e, [3u32, n]);
        Vec::<u32>::push_back(&mut xs, n.wrapping_add(1));
        let key = Vec::iter(&xs).next().unwrap();
        let mut index: Map<u32, u32> = Map::new(&e);
        Map::set(&mut index, key, Vec::last(&xs).unwrap());
        let saved = Map::<u32, u32>::get(&index, key).unwrap();
        let mut data = Bytes::new(&e);
        Bytes::extend_from_array::<2>(&mut data, &[1u8, 2]);
        let clock = Bytes::env(&data).ledger();
        (
            saved,
            Bytes::len(&data),
            Val::is_void(raw),
            clock.sequence(),
        )
    }

    pub fn view(e: Env, raw: Vec<Val>, i: u32) -> (u32, u32, u32) {
        let xs = Vec::<u32>::try_from_val(&e, &&raw).unwrap_infallible();
        let mut next = i;
        let item = UnwrapOptimized::expect_optimized(xs.get(i), {
            next = next.wrapping_add(1);
            "missing"
        });
        let incremented = UnwrapOptimized::unwrap_optimized(item.checked_add(1));
        (item, incremented, next)
    }

    pub fn verify_read(e: Env, k: u32, n: u32) -> bool {
        let entries = e.storage().persistent();
        entries.remove(&k);
        let missing = read::<_, u32>(&entries, &k).is_none();
        entries.set(&k, &n);
        let present: Option<u32> = read(&entries, &k);
        missing && present == Some(n)
    }

    pub fn read_word(e: Env, k: Symbol, n: u32) -> u32 {
        let s = e.storage().temporary();
        s.set(&k, &n);
        let raw = s.get::<_, Val>(&k).unwrap();
        u32::try_from_val(&e, &raw).unwrap()
    }

    pub fn retype(e: Env, k: Symbol, n: u32, wrong: bool) -> u32 {
        let s = e.storage().temporary();
        s.set(&k, &n);
        if wrong {
            s.set(&k, &true);
        }
        let item: Option<u32> = s.get(&k);
        item.unwrap_or(19)
    }

    pub fn present_word(e: Env, k: Symbol) -> (bool, bool, bool) {
        let s = e.storage().temporary();
        s.remove(&k);
        let missing = s.get::<_, Val>(&k).is_none();
        let raw = Val::from_void().to_val();
        s.set(&k, &raw);
        let stored: Option<Val> = s.get(&k);
        (missing, stored.is_some(), stored.unwrap().is_void())
    }

    pub fn bump_word(e: Env, k: Symbol, n: u32) -> u32 {
        let s = e.storage().temporary();
        let raw: Val = n.into_val(&e);
        s.set(&k, &raw);
        s.update(&k, |x: Option<u32>| x.unwrap_or(0).wrapping_add(1));
        s.get::<_, u32>(&k).unwrap_or(15)
    }

    pub fn legacy(e: Env, id: u32, ok: bool) -> u32 {
        if !ok {
            soroban_sdk::panic_error!(&e, Error::from_contract_error(id));
        }
        id
    }

    pub fn labels(e: &Env, id: u32, ok: bool) -> (String, u32) {
        let mut read = id;
        Env::logger(e).add(
            "lookup {}",
            &[{
                read = read.wrapping_add(1);
                read
            }
            .into_val(e)],
        );
        if !ok {
            Env::panic_with_error::<Error>(e, Error::from_contract_error(id));
        }
        (String::from_slice(e, "label"), read)
    }

    pub fn audit(e: Env, id: u32) -> (u32, u32) {
        soroban_sdk::assert_in_contract!(&e);
        let mut read = id;
        e.logs().log(
            "read {}",
            &[{
                read = read.wrapping_add(1);
                read
            }
            .into_val(&e)],
        );
        e.events()
            .publish::<(Symbol, u32), u32>((symbol_short!("audit"), id), id);
        (e.ledger().protocol_version(), read)
    }

    pub fn replay(e: Env, topics: Vec<Val>, value: Val) {
        e.events().publish::<Vec<Val>, _>(topics, value);
        e.events().publish::<(&str,), &[u8]>(("kind",), b"kind");
    }

    pub fn draw(e: Env, lo: u64, hi: u64) -> u64 {
        e.prng().u64_in_range(lo..=hi)
    }

    pub fn upload(e: Env, wasm: Bytes) -> BytesN<32> {
        e.deployer().upload_contract_wasm(wasm)
    }

    pub fn install(e: Env, salt: BytesN<32>, hash: BytesN<32>) -> Address {
        e.deployer().with_current_contract(salt).deploy(hash)
    }

    pub fn install_v2(e: Env, salt: BytesN<32>, hash: BytesN<32>) -> Address {
        e.deployer()
            .with_current_contract(salt)
            .deploy_v2::<()>(hash, ())
    }

    pub fn replace(e: Env, hash: BytesN<32>) {
        e.deployer().update_current_contract_wasm(hash);
    }
}
