//! Run the transaction simulation API on each pre-call ledger. SDK snapshots
//! record the final state, but a read of a different absent key can leave
//! indistinguishable state, access counts and byte totals.
use super::Guest;
use soroban_env_host::{
    budget::Budget,
    e2e_invoke::{
        invoke_host_function_in_recording_mode, LedgerEntryChange, LedgerEntryLiveUntilChange,
        RecordingInvocationAuthMode,
    },
};
use soroban_sdk::{
    xdr::{
        AccountId, ContractEvent, HostFunction, InvokeContractArgs, LedgerEntry, LedgerKey, Limits,
        PublicKey, ReadXdr, ScAddress, ScVal, SorobanAuthorizationEntry, Uint256,
    },
    Address, Error,
};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Debug, PartialOrd, Ord, Eq, PartialEq)]
enum Key {
    Program(usize),
    Ledger(Box<LedgerKey>),
}

#[derive(Debug, PartialEq)]
struct Footprint {
    read_only: Vec<Key>,
    read_write: Vec<Key>,
    restored: Vec<Key>,
}

#[derive(Debug, PartialEq)]
struct Change {
    read_only: bool,
    value: Option<LedgerEntry>,
    ttl: Option<LedgerEntryLiveUntilChange>,
    rent_bytes: Option<(u32, u32)>,
}

#[derive(Debug, PartialEq)]
struct Traffic {
    disk_read_bytes: u32,
    write_bytes: u32,
    output_bytes: u32,
}

pub(super) struct Simulation {
    changes: BTreeMap<Key, Change>,
    events: Vec<ContractEvent>,
    traffic: Traffic,
    footprint: Footprint,
    auth: Vec<SorobanAuthorizationEntry>,
    pub(super) result: Result<ScVal, Error>,
    pub(super) instructions: u32,
}

impl Guest {
    fn key(&self, k: &LedgerKey) -> Key {
        if let LedgerKey::ContractCode(code) = k {
            if let Some(i) = self.programs.iter().position(|(_, h)| *h == code.hash) {
                return Key::Program(i);
            }
        }
        Key::Ledger(Box::new(k.clone()))
    }

    // Recording mode can continue past an authorization request that
    // stops a direct call. Compare the transaction it would actually write.
    fn changes(&self, changes: Vec<LedgerEntryChange>) -> BTreeMap<Key, Change> {
        let mut output = BTreeMap::new();
        for change in changes {
            let mut raw = LedgerKey::from_xdr(change.encoded_key, Limits::none()).unwrap();
            let key = self.key(&raw);
            let mut ttl = change.ttl_change;
            let rent_bytes = if matches!(key, Key::Program(_)) {
                // Only each original program's key hash and code rent depend
                // on its bytes. Keep its identity, durability and lifetime.
                if let Some(ttl) = &mut ttl {
                    ttl.key_hash.clear();
                }
                None
            } else {
                Some((
                    change.old_entry_size_bytes_for_rent,
                    change.new_entry_size_bytes_for_rent,
                ))
            };
            let value = change.encoded_new_value.map(|bytes| {
                let mut entry = LedgerEntry::from_xdr(bytes, Limits::none()).unwrap();
                self.normalize_entry(&mut raw, &mut entry.data);
                entry
            });
            let item = Change {
                read_only: change.read_only,
                value,
                ttl,
                rent_bytes,
            };
            assert!(
                output.insert(key, item).is_none(),
                "duplicate ledger change"
            );
        }
        output
    }

    pub(super) fn simulate(
        &self,
        address: &Address,
        method: &str,
        args: &[ScVal],
        approval: Option<&SorobanAuthorizationEntry>,
    ) -> Simulation {
        let snapshot = self.env.to_ledger_snapshot();
        let host_fn = HostFunction::InvokeContract(InvokeContractArgs {
            contract_address: ScAddress::from(address),
            function_name: method.try_into().unwrap(),
            args: args.to_vec().try_into().unwrap(),
        });
        // Normal simulation records each authorization a transaction would
        // need. The direct SDK invocation separately enforces supplied auth.
        // For signed custom-account tests also run the exact credential here.
        let auth_mode = match approval {
            None => RecordingInvocationAuthMode::recording(false, false),
            Some(entry) => RecordingInvocationAuthMode::Enforcing(vec![entry.clone()]),
        };
        let call = invoke_host_function_in_recording_mode(
            &Budget::default(),
            false,
            &host_fn,
            &AccountId(PublicKey::PublicKeyTypeEd25519(Uint256([77; 32]))),
            auth_mode,
            snapshot.ledger_info(),
            Rc::new(snapshot),
            [73; 32],
            &mut Vec::new(),
        )
        .unwrap_or_else(|e| panic!("could not simulate {method}: {e:?}"));
        let fp = call.resources.footprint;
        let keys = |list: &[LedgerKey]| {
            let mut keys: Vec<_> = list.iter().map(|k| self.key(k)).collect();
            keys.sort_unstable();
            keys
        };
        let mut restored: Vec<_> = call
            .restored_rw_entry_indices
            .iter()
            .map(|&i| self.key(&fp.read_write[i as usize]))
            .collect();
        restored.sort_unstable();
        let mut events = call.contract_events;
        for event in &mut events {
            self.normalize_event(event);
        }
        Simulation {
            events,
            changes: self.changes(call.ledger_changes),
            traffic: Traffic {
                disk_read_bytes: call.resources.disk_read_bytes,
                write_bytes: call.resources.write_bytes,
                output_bytes: call.contract_events_and_return_value_size,
            },
            footprint: Footprint {
                read_only: keys(&fp.read_only),
                read_write: keys(&fp.read_write),
                restored,
            },
            result: call.invoke_result.map_err(|e| e.error),
            auth: call.auth,
            instructions: call.resources.instructions,
        }
    }
}

pub(super) fn compare(method: &str, success: bool, actual: &Simulation, reference: &Simulation) {
    assert_eq!(
        actual.footprint, reference.footprint,
        "{method} ledger footprint diverged"
    );
    assert_eq!(
        actual.auth, reference.auth,
        "{method} simulated authorizations diverged"
    );
    assert_eq!(
        actual.result, reference.result,
        "{method} simulation outcome diverged"
    );
    assert_eq!(
        actual.changes, reference.changes,
        "{method} simulated ledger changes diverged"
    );
    assert_eq!(
        actual.events, reference.events,
        "{method} simulated events diverged"
    );
    assert_eq!(
        actual.traffic, reference.traffic,
        "{method} simulated transaction sizes diverged"
    );
    assert!(
        actual.instructions <= reference.instructions,
        "{method} simulation CPU on Rattle exceeded the Rust guest ({} > {})",
        actual.instructions,
        reference.instructions
    );
    // A missing signature can fail a direct invocation that succeeded in
    // recording mode. A successful direct call must be simulatable.
    if success {
        assert!(
            actual.result.is_ok(),
            "{method} simulation failed: {:?}",
            actual.result
        );
    }
}
