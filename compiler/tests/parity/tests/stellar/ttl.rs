//! Exercise the real Stellar TTL example against a controlled ledger clock.
//! Simulate before reading any expired key. A direct SDK read can restore it.
use super::{deploy, Guest, Pair};
use crate::simulation::Key;
use soroban_sdk::{
    symbol_short,
    testutils::{
        storage::{Instance as _, Persistent as _, Temporary as _},
        Deployer as _, Ledger as _,
    },
    xdr::{
        ContractDataDurability, LedgerKey, LedgerKeyContractCode, LedgerKeyContractData, Limits,
        ScErrorCode, ScErrorType, ScVal, WriteXdr,
    },
    Error,
};
use Entry::*;

const START: u32 = 100_000;

#[derive(Clone, Copy)]
enum Entry {
    Code,
    Instance,
    Persistent,
    Temporary,
}

impl Entry {
    fn key(self, g: &Guest) -> Key {
        let key = match self {
            Code => return Key::Program(0),
            Instance => ScVal::LedgerKeyContractInstance,
            // DataKey::MyKey is a single-symbol contracttype union.
            Persistent | Temporary => ScVal::Vec(Some(
                vec![ScVal::Symbol("MyKey".try_into().unwrap())]
                    .try_into()
                    .unwrap(),
            )),
        };
        Key::Ledger(Box::new(LedgerKey::ContractData(LedgerKeyContractData {
            contract: (&g.address).into(),
            key,
            durability: match self {
                Temporary => ContractDataDurability::Temporary,
                _ => ContractDataDurability::Persistent,
            },
        })))
    }
}

fn assert_values(p: &Pair, persistent: u32, [instance, code]: [u32; 2], temporary: u32) {
    for g in [&p.rust, &p.rattle] {
        let e = &g.env;
        e.as_contract(&g.address, || {
            let k = soroban_sdk::vec![e, symbol_short!("MyKey")];
            let s = e.storage();
            assert_eq!(s.persistent().get::<_, i32>(&k), Some(0));
            assert_eq!(s.instance().get::<_, i32>(&k), Some(1));
            assert_eq!(s.temporary().get::<_, i32>(&k), Some(2));
            assert_eq!(s.persistent().get_ttl(&k), persistent);
            assert_eq!(s.instance().get_ttl(), instance);
            assert_eq!(s.temporary().get_ttl(&k), temporary);
        });
        assert_eq!(e.deployer().get_contract_code_ttl(&g.address), code);
    }
}

fn setup() -> Pair {
    let (p, ()) = deploy("ttl", |g, wasm| {
        g.env.ledger().with_mut(|li| {
            li.sequence_number = START;
            li.min_persistent_entry_ttl = 500;
            li.min_temp_entry_ttl = 100;
            li.max_entry_ttl = 15_000;
        });
        g.register(&g.address.clone(), wasm, ());
    });
    p.returns("setup", (), ());
    // The minimum TTL includes the creation ledger. SDK register_at
    // seeds the supplied address's instance at sequence + 1, while
    // uploading the Wasm uses the configured persistent minimum.
    assert_values(&p, 499, [1, 499], 99);
    p.returns("extend_persistent", (), ());
    p.returns("extend_instance", (), ());
    p.returns("extend_temporary", (), ());
    assert_values(&p, 5_000, [10_000; 2], 7_000);
    p
}

fn advance(p: &Pair, elapsed: u32) {
    for g in [&p.rust, &p.rattle] {
        g.env.ledger().set_sequence_number(START + elapsed);
    }
}

// Entries name every touched key and the last live ledger before and after
// the call, relative to START. Restoring an archived key is a full write,
// whereas extending a live key changes its TTL in the read-only footprint.
fn extend(p: &Pair, elapsed: u32, method: &str, entries: &[(Entry, u32, u32)]) {
    advance(p, elapsed);
    let expected = [&p.rust, &p.rattle].map(|g| {
        let tx = g.simulate(&g.address, method, &[], None);
        assert_eq!(tx.result, Ok(ScVal::Void));
        tx.check_effects(&[]);
        assert_eq!(tx.changes.len(), entries.len());
        let mut read_only = vec![];
        let mut restored = vec![];
        let mut bytes = 0;
        // Build the expected post-call ledger from the raw pre-call XDR.
        // Only the specified lifetimes may change. In particular the
        // original program bytes and instance executable must survive.
        let mut ledger = g.env.to_ledger_snapshot();
        for &(entry, from, to) in entries {
            let key = entry.key(g);
            let mut raw = match &key {
                Key::Program(i) => LedgerKey::ContractCode(LedgerKeyContractCode {
                    hash: g.programs[*i].1.clone(),
                }),
                Key::Ledger(k) => k.as_ref().clone(),
            };
            let (_, (value, live)) = ledger
                .ledger_entries
                .iter_mut()
                .find(|(id, _)| id.as_ref() == &raw)
                .unwrap();
            assert_eq!(*live, Some(START + from));
            *live = Some(START + to);
            let change = &tx.changes[&key];
            let ttl = change.ttl.as_ref().unwrap();
            assert_eq!(ttl.new_live_until_ledger, START + to);
            if from < elapsed {
                assert!(!change.read_only);
                assert_eq!(ttl.old_live_until_ledger, 0);
                bytes += value.to_xdr(Limits::none()).unwrap().len() as u32;
                let mut normalized = value.as_ref().clone();
                g.normalize_entry(&mut raw, &mut normalized.data);
                assert_eq!(change.value.as_ref(), Some(&normalized));
                restored.push(key);
            } else {
                assert!(change.read_only && change.value.is_none());
                assert_eq!(ttl.old_live_until_ledger, START + from);
                read_only.push(key);
            }
        }
        read_only.sort_unstable();
        restored.sort_unstable();
        assert_eq!(tx.footprint.read_only, read_only);
        assert_eq!(tx.footprint.read_write, restored);
        assert_eq!(tx.footprint.restored, restored);
        assert_eq!(tx.traffic.disk_read_bytes, bytes);
        assert_eq!(tx.traffic.write_bytes, bytes);
        (g, restored.len() as u32, bytes, ledger)
    });
    p.returns(method, (), ());
    for (g, count, bytes, ledger) in expected {
        let cost = g.env.cost_estimate().resources();
        assert_eq!(cost.disk_read_entries, count);
        assert_eq!(cost.write_entries, count);
        assert_eq!(cost.disk_read_bytes, bytes);
        assert_eq!(cost.write_bytes, bytes);
        assert_eq!(g.env.to_ledger_snapshot(), ledger);
    }
}

#[test]
fn extension_thresholds_include_the_exact_boundary() {
    let p = setup();
    advance(&p, 3_999);
    p.returns("extend_persistent", (), ());
    p.returns("extend_temporary", (), ());
    assert_values(&p, 1_001, [6_001; 2], 3_001);
    advance(&p, 4_000);
    p.returns("extend_persistent", (), ());
    p.returns("extend_temporary", (), ());
    assert_values(&p, 5_000, [6_000; 2], 7_000);
    advance(&p, 7_999);
    p.returns("extend_instance", (), ());
    assert_values(&p, 1_001, [2_001; 2], 3_001);
    advance(&p, 8_000);
    p.returns("extend_instance", (), ());
    assert_values(&p, 1_000, [10_000; 2], 3_000);
}

#[test]
fn persistent_restoration_starts_one_ledger_after_expiry() {
    for elapsed in [5_000, 5_001] {
        let p = setup();
        extend(
            &p,
            elapsed,
            "extend_persistent",
            &[
                (Code, 10_000, 10_000),
                (Instance, 10_000, 10_000),
                (Persistent, 5_000, elapsed + 5_000),
            ],
        );
        assert_values(&p, 5_000, [10_000 - elapsed; 2], 7_000 - elapsed);
    }
}

#[test]
fn archived_instance_and_persistent_data_are_restored_together() {
    let p = setup();
    for g in [&p.rust, &p.rattle] {
        // Unlike the native example, Wasm adds a distinct code entry.
        // Keep it live so this isolates the two archived data entries.
        g.env
            .deployer()
            .extend_ttl_for_code(g.address.clone(), 10_000, 14_000);
    }
    extend(
        &p,
        10_001,
        "extend_persistent",
        &[
            (Code, 14_000, 14_000),
            (Instance, 10_000, 10_500),
            (Persistent, 5_000, 15_001),
        ],
    );
    for g in [&p.rust, &p.rattle] {
        g.env.as_contract(&g.address, || {
            let k = soroban_sdk::vec![&g.env, symbol_short!("MyKey")];
            let s = g.env.storage();
            assert_eq!(s.instance().get::<_, i32>(&k), Some(1));
            assert_eq!(s.instance().get_ttl(), 499);
            assert_eq!(s.persistent().get::<_, i32>(&k), Some(0));
            assert_eq!(s.persistent().get_ttl(&k), 5_000);
        });
    }
}

#[test]
fn archived_wasm_restores_the_original_code_instance_and_signed_data() {
    // The same call at the inclusive endpoint restores the persistent
    // data alone. On the following ledger the two other keys join it.
    for (elapsed, remaining) in [(10_000, 0), (10_001, 499)] {
        let p = setup();
        let last = elapsed + remaining;
        extend(
            &p,
            elapsed,
            "extend_persistent",
            &[
                (Code, 10_000, last),
                (Instance, 10_000, last),
                (Persistent, 5_000, elapsed + 5_000),
            ],
        );
        for g in [&p.rust, &p.rattle] {
            g.env.as_contract(&g.address, || {
                let k = soroban_sdk::vec![&g.env, symbol_short!("MyKey")];
                let s = g.env.storage();
                assert_eq!(s.instance().get::<_, i32>(&k), Some(1));
                assert_eq!(s.instance().get_ttl(), remaining);
                assert_eq!(s.persistent().get::<_, i32>(&k), Some(0));
                assert_eq!(s.persistent().get_ttl(&k), 5_000);
                assert!(!s.temporary().has(&k));
            });
            assert_eq!(
                g.env.deployer().get_contract_code_ttl(&g.address),
                remaining
            );
        }
    }
}

#[test]
fn temporary_data_survives_the_last_ledger_and_cannot_be_restored() {
    let p = setup();
    extend(
        &p,
        7_000,
        "extend_temporary",
        &[
            (Code, 10_000, 10_000),
            (Instance, 10_000, 10_000),
            (Temporary, 7_000, 14_000),
        ],
    );
    for g in [&p.rust, &p.rattle] {
        g.env.as_contract(&g.address, || {
            let k = soroban_sdk::vec![&g.env, symbol_short!("MyKey")];
            let t = g.env.storage().temporary();
            assert_eq!(t.get::<_, i32>(&k), Some(2));
            assert_eq!(t.get_ttl(&k), 7_000);
        });
    }

    let p = setup();
    advance(&p, 7_001);
    let missing = Error::from((ScErrorType::Storage, ScErrorCode::MissingValue));
    for g in [&p.rust, &p.rattle] {
        let tx = g.simulate(&g.address, "extend_temporary", &[], None);
        let mut keys = [Code.key(g), Instance.key(g), Temporary.key(g)];
        keys.sort_unstable();
        assert_eq!(tx.result, Err(missing));
        tx.check_effects(&[]);
        assert_eq!(tx.footprint.read_only, keys);
        assert!(tx.footprint.read_write.is_empty());
        assert!(tx.footprint.restored.is_empty());
        assert_eq!(tx.traffic.disk_read_bytes, 0);
        assert_eq!(tx.traffic.write_bytes, 0);
    }
    // The simulator exposes the storage failure. The SDK's try_call
    // collapses recoverable host errors to Context/InvalidAction.
    assert_eq!(
        p.compare("extend_temporary", ()),
        Err((ScErrorType::Context, ScErrorCode::InvalidAction).into())
    );
    for g in [&p.rust, &p.rattle] {
        g.env.as_contract(&g.address, || {
            let k = soroban_sdk::vec![&g.env, symbol_short!("MyKey")];
            assert!(!g.env.storage().temporary().has(&k));
        });
    }
}
