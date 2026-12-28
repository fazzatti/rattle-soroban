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
        AccountId, ContractDataDurability, ContractEvent, ContractExecutable, Hash, HostFunction,
        InvokeContractArgs, LedgerEntry, LedgerEntryData, LedgerKey, Limits, PublicKey, ReadXdr,
        ScAddress, ScVal, SorobanAuthorizationEntry, Uint256, WriteXdr,
    },
    Address, Error,
};
use std::{collections::BTreeMap, rc::Rc};

mod rent;

#[derive(Debug, PartialOrd, Ord, Eq, PartialEq)]
pub(super) enum Key {
    Program(usize),
    Ledger(Box<LedgerKey>),
}

#[derive(Debug, PartialEq)]
pub(super) struct Footprint {
    pub(super) read_only: Vec<Key>,
    pub(super) read_write: Vec<Key>,
    pub(super) restored: Vec<Key>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Change {
    pub(super) read_only: bool,
    pub(super) value: Option<LedgerEntry>,
    pub(super) ttl: Option<LedgerEntryLiveUntilChange>,
    rent_bytes: Option<(u32, u32)>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Traffic {
    pub(super) disk_read_bytes: u32,
    pub(super) write_bytes: u32,
    pub(super) output_bytes: u32,
}

pub(super) struct Simulation {
    pub(super) request_sha256: String,
    pub(super) ledger_sha256: String,
    pub(super) auth_mode: &'static str,
    pub(super) replacement: Option<Hash>,
    pub(super) changes: BTreeMap<Key, Change>,
    pub(super) events: Vec<ContractEvent>,
    pub(super) traffic: Traffic,
    pub(super) rent: rent::Rent,
    restored_code_bytes: u32,
    pub(super) footprint: Footprint,
    pub(super) auth: Vec<SorobanAuthorizationEntry>,
    pub(super) result: Result<ScVal, Error>,
    pub(super) instructions: u32,
    pub(super) memory: u64,
    pub(super) budget: Budget,
}

// An offline identifier for matching workloads across compiler builds.
// Hash the original XDR and the authorization mode outside both host
// budgets. Repeated requests can see different ledger state.
fn request_id(host_fn: &HostFunction, approvals: Option<&[SorobanAuthorizationEntry]>) -> String {
    use k256::sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(host_fn.to_xdr(Limits::none()).unwrap());
    hash.update([u8::from(approvals.is_some())]);
    for entry in approvals.unwrap_or_default() {
        hash.update(entry.to_xdr(Limits::none()).unwrap());
    }
    format!("{:x}", hash.finalize())
}

type Entries = Vec<(Box<LedgerKey>, (Box<LedgerEntry>, Option<u32>))>;

impl Guest {
    // Different initial balances, flags, entry lifetimes or ledger headers
    // can change the cost of identical XDR requests. Use the same program
    // normalization as the state oracle, retaining the registered index,
    // each instance's storage, and all replacement code. Encoding is
    // off-meter and independent of the snapshot's internal entry order.
    fn ledger_id(&self, info: &soroban_env_host::LedgerInfo, mut entries: Entries) -> String {
        use k256::sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        hash.update(b"pre-call ledger v1");
        hash.update(info.protocol_version.to_be_bytes());
        hash.update(info.sequence_number.to_be_bytes());
        hash.update(info.timestamp.to_be_bytes());
        hash.update(info.network_id);
        hash.update(info.base_reserve.to_be_bytes());
        hash.update(info.min_temp_entry_ttl.to_be_bytes());
        hash.update(info.min_persistent_entry_ttl.to_be_bytes());
        hash.update(info.max_entry_ttl.to_be_bytes());
        for (key, (entry, _)) in &mut entries {
            self.normalize_entry(key, &mut entry.data);
        }
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        for (key, (entry, ttl)) in entries {
            hash.update(key.to_xdr(Limits::none()).unwrap());
            hash.update(entry.to_xdr(Limits::none()).unwrap());
            hash.update(ttl.to_xdr(Limits::none()).unwrap());
        }
        format!("{:x}", hash.finalize())
    }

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
        self.simulate_with_auths(address, method, args, approval.map(std::slice::from_ref))
    }

    // None discovers required authorizations. Some(&[]) deliberately
    // enforces an empty authorization set rather than recording a request.
    pub(super) fn simulate_with_auths(
        &self,
        address: &Address,
        method: &str,
        args: &[ScVal],
        approvals: Option<&[SorobanAuthorizationEntry]>,
    ) -> Simulation {
        let snapshot = Rc::new(self.env.to_ledger_snapshot());
        // Read the *pre-call* executable without making another metered
        // invocation. An upgrade itself still runs the original guest.
        // For __check_auth this is the measured account, not the caller.
        let value = |owner: &ScAddress, key: ScVal| {
            snapshot.ledger_entries.iter().find_map(|(_, (entry, _))| {
                let LedgerEntryData::ContractData(data) = &entry.data else {
                    return None;
                };
                (&data.contract == owner
                    && data.durability == ContractDataDurability::Persistent
                    && data.key == key)
                    .then_some(&data.val)
            })
        };
        let Some(ScVal::ContractInstance(instance)) = value(
            &ScAddress::from(&self.address),
            ScVal::LedgerKeyContractInstance,
        ) else {
            panic!("missing measured contract instance")
        };
        let active = match &instance.executable {
            ContractExecutable::Wasm(hash) => hash.clone(),
            // The host resolves a subscribed tag in its owner's persistent
            // ledger data before loading the Wasm. Check the resolved hash.
            ContractExecutable::ExternalRef(r) => {
                let Some(ScVal::Bytes(bytes)) =
                    value(&r.executable_owner, ScVal::ExecutableTag(r.tag.clone()))
                else {
                    panic!("missing executable reference")
                };
                Hash(
                    bytes
                        .as_slice()
                        .try_into()
                        .expect("invalid executable hash"),
                )
            }
            ContractExecutable::StellarAsset => panic!("expected measured Wasm contract"),
        };
        let replacement = (&active != self.registered_hash()).then_some(active);
        let host_fn = HostFunction::InvokeContract(InvokeContractArgs {
            contract_address: ScAddress::from(address),
            function_name: method.try_into().unwrap(),
            args: args.to_vec().try_into().unwrap(),
        });
        // Normal simulation records each authorization a transaction would
        // need. The direct SDK invocation separately enforces supplied auth.
        // For signed calls also enforce every supplied credential here.
        let (auth_mode, mode) = match approvals {
            None => (
                RecordingInvocationAuthMode::recording(false, false),
                "recording",
            ),
            Some(entries) => (
                RecordingInvocationAuthMode::Enforcing(entries.to_vec()),
                "enforcing",
            ),
        };
        let budget = Budget::default();
        let call = invoke_host_function_in_recording_mode(
            &budget,
            false,
            &host_fn,
            &AccountId(PublicKey::PublicKeyTypeEd25519(Uint256([77; 32]))),
            auth_mode,
            snapshot.ledger_info(),
            snapshot.clone(),
            [73; 32],
            &mut Vec::new(),
        )
        .unwrap_or_else(|e| panic!("could not simulate {method}: {e:?}"));
        let fp = call.resources.footprint;
        if self.reopened {
            // The SDK snapshot backs lazy reads. Host 30.0.1 takes its
            // initial rent sizes from the in-memory map *only*. A read
            // of a still-lazy entry would look like a brand new lease.
            // Load exactly the existing keys in this call's simulated
            // footprint, without inserting missing keys, adjusting TTLs
            // or warming unrelated programs. The meter resets the budget
            // and the footprint when the direct invocation begins.
            for key in fp.read_only.iter().chain(fp.read_write.iter()) {
                if let Some((_, (entry, ttl))) = snapshot
                    .ledger_entries
                    .iter()
                    .find(|(k, _)| k.as_ref() == key)
                {
                    let (loaded, live_until) = self
                        .env
                        .host()
                        .get_ledger_entry(&Rc::new(key.clone()))
                        .unwrap()
                        .expect("missing simulated pre-state");
                    assert_eq!((loaded.as_ref(), live_until), (entry.as_ref(), *ttl));
                }
            }
            assert_eq!(&self.env.to_ledger_snapshot(), snapshot.as_ref());
        }
        let keys = |list: &[LedgerKey]| {
            let mut keys: Vec<_> = list.iter().map(|k| self.key(k)).collect();
            keys.sort_unstable();
            keys
        };
        let mut restored = Vec::new();
        let mut restored_code_bytes = 0;
        for &i in &call.restored_rw_entry_indices {
            let raw = &fp.read_write[i as usize];
            let key = self.key(raw);
            // Only an explicit restoration of the target's original code
            // can explain a size difference. A same-key write, an upload
            // or an access to another program still compares byte for byte.
            if call.invoke_result.is_ok()
                && matches!(&key, Key::Program(j) if self.programs[*j].0 == ScAddress::from(address))
            {
                assert_eq!(restored_code_bytes, 0, "duplicate target code restoration");
                let (_, (entry, live)) = snapshot
                    .ledger_entries
                    .iter()
                    .find(|(k, _)| k.as_ref() == raw)
                    .unwrap();
                assert!(live.is_some_and(|last| last < snapshot.sequence_number));
                let (LedgerKey::ContractCode(k), LedgerEntryData::ContractCode(code)) =
                    (raw, &entry.data)
                else {
                    panic!("registered program is not contract code")
                };
                assert_eq!(code.hash, k.hash);
                let encoded_key = raw.to_xdr(Limits::none()).unwrap();
                let change = call
                    .ledger_changes
                    .iter()
                    .find(|c| c.encoded_key == encoded_key)
                    .unwrap();
                let original = entry.to_xdr(Limits::none()).unwrap();
                assert!(!change.read_only);
                assert_eq!(change.old_entry_size_bytes_for_rent, 0);
                assert_eq!(change.encoded_new_value.as_ref(), Some(&original));
                restored_code_bytes = u32::try_from(original.len()).unwrap();
            }
            restored.push(key);
        }
        restored.sort_unstable();
        let mut events = call.contract_events;
        for event in &mut events {
            self.normalize_event(event);
        }
        Simulation {
            request_sha256: request_id(&host_fn, approvals),
            ledger_sha256: self.ledger_id(&snapshot.ledger_info(), snapshot.ledger_entries.clone()),
            auth_mode: mode,
            replacement,
            events,
            restored_code_bytes,
            rent: rent::measure(
                &call.ledger_changes,
                snapshot.sequence_number,
                call.invoke_result.is_ok(),
            ),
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
            memory: budget.get_mem_bytes_consumed().unwrap(),
            budget,
        }
    }
}

impl Simulation {
    // Keep both raw byte totals for reports. Compare the non-code portion
    // only after checking the full serialized Wasm entry above. Ordinary
    // invocations continue to require exact equality of both totals.
    pub(super) fn non_code_bytes(&self, read: u32, written: u32) -> (u32, u32) {
        let code = self.restored_code_bytes;
        if code > 0 {
            assert_eq!(read, self.traffic.disk_read_bytes);
            assert_eq!(written, self.traffic.write_bytes);
        }
        (
            read.checked_sub(code).unwrap(),
            written.checked_sub(code).unwrap(),
        )
    }

    fn comparable_traffic(&self) -> Traffic {
        let (disk_read_bytes, write_bytes) =
            self.non_code_bytes(self.traffic.disk_read_bytes, self.traffic.write_bytes);
        Traffic {
            disk_read_bytes,
            write_bytes,
            output_bytes: self.traffic.output_bytes,
        }
    }

    // Failed calls may retain diagnostic traces on the test host. They
    // must never yield writes or publishable events in a transaction.
    #[cfg(feature = "stellar-examples")]
    pub(super) fn check_effects(&self, committed: &[ContractEvent]) {
        assert_eq!(self.events, committed);
        if self.result.is_err() {
            assert!(self.changes.is_empty());
        }
    }
}

pub(super) fn compare(method: &str, success: bool, actual: &Simulation, reference: &Simulation) {
    assert_eq!(
        actual.request_sha256, reference.request_sha256,
        "{method} simulation request diverged"
    );
    assert_eq!(
        actual.ledger_sha256, reference.ledger_sha256,
        "{method} pre-call ledger diverged"
    );
    assert_eq!(
        actual.auth_mode, reference.auth_mode,
        "{method} simulation authorization mode diverged"
    );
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
        actual.comparable_traffic(),
        reference.comparable_traffic(),
        "{method} simulated transaction sizes diverged"
    );
    assert!(
        actual.instructions <= reference.instructions,
        "{method} simulation CPU on Rattle exceeded the Rust guest ({} > {})",
        actual.instructions,
        reference.instructions
    );
    assert!(
        actual.memory <= reference.memory,
        "{method} simulation memory on Rattle exceeded the Rust guest ({} > {})",
        actual.memory,
        reference.memory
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

#[test]
fn pre_call_identifiers_bind_metadata_storage_and_expiration_independent_of_order() {
    let pair = super::Pair::new("buffer");
    let guest = &pair.rust;
    let snapshot = guest.env.to_ledger_snapshot();
    let mut info = snapshot.ledger_info();
    let mut entries = snapshot.ledger_entries;
    assert!(entries.len() >= 2);
    let original = guest.ledger_id(&info, entries.clone());
    let other = pair.rattle.env.to_ledger_snapshot();
    assert_eq!(original, pair.rattle.ledger_id(&info, other.ledger_entries));
    entries.reverse();
    assert_eq!(original, guest.ledger_id(&info, entries.clone()));
    info.sequence_number += 1;
    assert_ne!(original, guest.ledger_id(&info, entries.clone()));
    info.sequence_number -= 1;
    let index = entries
        .iter()
        .position(|(_, (entry, _))| matches!(entry.data, LedgerEntryData::ContractData(_)))
        .unwrap();
    let mut expired = entries.clone();
    expired[index].1 .1 = Some(info.sequence_number);
    assert_ne!(original, guest.ledger_id(&info, expired));
    let LedgerEntryData::ContractData(item) = &mut entries[index].1 .0.data else {
        unreachable!()
    };
    let ScVal::ContractInstance(instance) = &mut item.val else {
        unreachable!()
    };
    instance.storage = Some(
        vec![soroban_sdk::xdr::ScMapEntry {
            key: ScVal::U32(1),
            val: ScVal::U32(7),
        }]
        .try_into()
        .unwrap(),
    );
    assert_ne!(original, guest.ledger_id(&info, entries));
}
