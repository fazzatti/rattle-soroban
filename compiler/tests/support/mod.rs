//! Run the emitted Wasm independently of the symbolic verifier. Each test
//! observes storage, authorization requests and published events independently.
pub(crate) mod case;

use wasmi::{Caller, Engine, Instance, Linker, Module, Store};

pub const COUNT: i64 = 175_350_020_366; // Soroban small symbol "count"

const OWNER: i64 = 227_419_010_830;
const GUARDED: i64 = 790_166_047_992_078;

pub fn tagged(value: u32) -> i64 {
    (i64::from(value) << 32) | 4
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ledger {
    pub value: Option<i64>,
    pub reads: usize,
    pub writes: usize,
    pub owner: Option<i64>,
    pub guarded: Option<i64>,
    pub signer: Option<i64>,
    pub auth_calls: Vec<i64>,
    pub events: Vec<(i64, i64)>,
    topics: Vec<Vec<i64>>,
}

impl Ledger {
    fn slot(&mut self, key: i64, symbol: i64) -> &mut Option<i64> {
        match symbol {
            OWNER => &mut self.owner,
            GUARDED => &mut self.guarded,
            _ => {
                assert_eq!(symbol, key);
                &mut self.value
            }
        }
    }
}

pub fn load(wasm: &[u8], key: i64) -> (Instance, Store<Ledger>) {
    let engine = Engine::default();
    let module = Module::new(&engine, wasm).unwrap();
    let mut store = Store::new(&engine, Ledger::default());
    let mut linker = Linker::new(&engine);

    // l.0 = has_contract_data, l.1 = get_contract_data, l._ = put_contract_data.
    // Soroban encodes instance storage as 2 and a successful void result as 2.
    linker
        .func_wrap(
            "l",
            "0",
            move |mut caller: Caller<'_, Ledger>, symbol: i64, kind: i64| {
                assert_eq!(kind, 2);
                let ledger = caller.data_mut();
                ledger.reads += 1;
                i64::from(ledger.slot(key, symbol).is_some())
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "l",
            "1",
            move |mut caller: Caller<'_, Ledger>, symbol: i64, kind: i64| {
                assert_eq!(kind, 2);
                let ledger = caller.data_mut();
                ledger.reads += 1;
                ledger
                    .slot(key, symbol)
                    .ok_or_else(|| wasmi::Error::new("missing instance key"))
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "l",
            "_",
            move |mut caller: Caller<'_, Ledger>, symbol: i64, value: i64, kind: i64| {
                assert_eq!(kind, 2);
                assert_eq!(value as u32, if symbol == OWNER { 77 } else { 4 });
                let ledger = caller.data_mut();
                ledger.writes += 1;
                *ledger.slot(key, symbol) = Some(value);
                2_i64
            },
        )
        .unwrap();
    linker
        .func_wrap("a", "0", |mut caller: Caller<'_, Ledger>, address: i64| {
            let ledger = caller.data_mut();
            ledger.auth_calls.push(address);
            if ledger.signer != Some(address) {
                return Err(wasmi::Error::new("owner did not authorize the call"));
            }
            Ok(2_i64)
        })
        .unwrap();
    linker
        .func_wrap("v", "_", |mut caller: Caller<'_, Ledger>| {
            let vectors = &mut caller.data_mut().topics;
            let index = vectors.len();
            vectors.push(vec![]);
            ((index as i64) << 32) | 75
        })
        .unwrap();
    linker
        .func_wrap(
            "v",
            "6",
            |mut caller: Caller<'_, Ledger>, vector: i64, topic: i64| {
                assert_eq!(vector as u32, 75);
                let vectors = &mut caller.data_mut().topics;
                let mut topics = vectors[(vector >> 32) as usize].clone();
                topics.push(topic);
                let index = vectors.len();
                vectors.push(topics);
                ((index as i64) << 32) | 75
            },
        )
        .unwrap();
    linker
        .func_wrap(
            "x",
            "1",
            |mut caller: Caller<'_, Ledger>, vector: i64, data: i64| {
                assert_eq!(vector as u32, 75);
                let ledger = caller.data_mut();
                let topics = &ledger.topics[(vector >> 32) as usize];
                assert_eq!(topics.len(), 1);
                ledger.events.push((topics[0], data));
                2_i64
            },
        )
        .unwrap();
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    (instance, store)
}
