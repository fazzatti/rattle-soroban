//! Local recording-mode upload costs. Each module gets a new empty ledger.
//! Never register a contract, invoke an export or send a transaction.
use k256::sha2::{Digest, Sha256};
use soroban_env_host::{
    budget::Budget,
    e2e_invoke::{
        extract_rent_changes, invoke_host_function_in_recording_mode, RecordingInvocationAuthMode,
    },
    vm::wasm_module_memory_cost,
};
use soroban_sdk::{
    testutils::Snapshot,
    xdr::{
        AccountId, ContractCodeEntryExt, ContractDataDurability, Hash, HostFunction, LedgerEntry,
        LedgerEntryData, LedgerEntryType, LedgerKey, LedgerKeyContractCode, Limits, PublicKey,
        ReadXdr, ScVal, Uint256, WriteXdr,
    },
};
use std::{collections::BTreeSet, env, fmt::Write as _, fs, io::Write as _, path::Path, rc::Rc};

#[derive(Debug, PartialEq, Eq)]
struct Upload {
    sha256: String,
    counters: Vec<(&'static str, u64)>,
}

// Derive the CSV header and values from the same ordered field list.
macro_rules! counters {
    ($($name:ident = $value:expr),+ $(,)?) => {
        vec![$((stringify!($name), $value as u64)),+]
    };
}

fn measure(wasm: &[u8]) -> Upload {
    let mut ledger = Snapshot::default().ledger;
    assert!(ledger.ledger_entries.is_empty());
    ledger.sequence_number = 100;
    ledger.timestamp = 1_000;
    let info = ledger.ledger_info();
    assert_eq!(
        (info.protocol_version, info.min_persistent_entry_ttl),
        (30, 4096)
    );
    let expected_expiry = info
        .min_live_until_ledger_checked(ContractDataDurability::Persistent)
        .unwrap();
    let sequence = info.sequence_number;
    let budget = Budget::default();
    let tx = invoke_host_function_in_recording_mode(
        &budget,
        false,
        &HostFunction::UploadContractWasm(wasm.try_into().unwrap()),
        &AccountId(PublicKey::PublicKeyTypeEd25519(Uint256([77; 32]))),
        RecordingInvocationAuthMode::recording(false, false),
        info,
        Rc::new(ledger),
        [73; 32],
        &mut Vec::new(),
    )
    .expect("recording the upload failed");
    let result = tx.invoke_result.expect("host rejected the module");
    let r = tx.resources;
    assert_eq!(
        u64::from(r.instructions),
        budget.get_cpu_insns_consumed().unwrap()
    );
    assert!(tx.auth.is_empty() && tx.contract_events.is_empty());
    assert_eq!(
        tx.contract_events_and_return_value_size as usize,
        result.to_xdr(Limits::none()).unwrap().len()
    );
    let digest = Sha256::digest(wasm);
    let ScVal::Bytes(returned) = result else {
        panic!("upload must return a code hash")
    };
    assert_eq!(returned.0.as_slice(), &digest[..]);

    let sha256 = format!("{digest:x}");
    let hash = Hash(digest.into());
    let key = LedgerKey::ContractCode(LedgerKeyContractCode { hash: hash.clone() });
    assert_eq!(r.disk_read_bytes, 0);
    assert!(r.footprint.read_only.is_empty() && tx.restored_rw_entry_indices.is_empty());
    assert_eq!(
        r.footprint.read_write.as_slice(),
        std::slice::from_ref(&key)
    );
    let [change] = tx.ledger_changes.as_slice() else {
        panic!("expected one code change")
    };
    assert!(!change.read_only);
    assert_eq!(change.encoded_key, key.to_xdr(Limits::none()).unwrap());
    assert_eq!(change.old_entry_size_bytes_for_rent, 0);
    let xdr = change
        .encoded_new_value
        .as_deref()
        .expect("missing uploaded code");
    assert_eq!(xdr.len(), r.write_bytes as usize);
    let entry = LedgerEntry::from_xdr(xdr, Limits::none()).unwrap();
    let LedgerEntryData::ContractCode(code) = entry.data else {
        panic!("expected contract code")
    };
    assert_eq!(code.hash, hash);
    assert_eq!(code.code.as_slice(), wasm);

    let ttl = change.ttl_change.as_ref().expect("missing code lifetime");
    assert_eq!(
        ttl.key_hash.as_slice(),
        &Sha256::digest(&change.encoded_key)[..]
    );
    assert_eq!(ttl.entry_type, LedgerEntryType::ContractCode);
    assert_eq!(ttl.durability, ContractDataDurability::Persistent);
    assert_eq!(ttl.old_live_until_ledger, 0);
    assert_eq!(ttl.new_live_until_ledger, expected_expiry);
    let lifetime = expected_expiry
        .checked_sub(sequence)
        .unwrap()
        .checked_add(1)
        .unwrap();
    let changes = extract_rent_changes(&tx.ledger_changes);
    let [rent] = changes.as_slice() else {
        panic!("expected new code rent")
    };
    assert!(rent.is_code_entry && rent.is_persistent);
    // Use a separate budget for the cross-check. The module's parsed
    // memory cost is distinct from guest linear memory and the host peak.
    let vm = wasm_module_memory_cost(
        &Budget::default(),
        &code.ext,
        wasm.len().try_into().unwrap(),
    )
    .unwrap();
    assert_eq!(
        u64::from(rent.new_size_bytes),
        vm.checked_add(xdr.len() as u64).unwrap()
    );
    let ContractCodeEntryExt::V1(v1) = code.ext else {
        panic!("missing stored module cost inputs")
    };
    let c = v1.cost_inputs;
    Upload {
        sha256,
        counters: counters! {
            wasm_bytes = wasm.len(),
            simulation_cpu = r.instructions,
            simulation_memory = budget.get_mem_bytes_consumed().unwrap(),
            simulation_wasm_alloc_bytes = budget.get_wasm_mem_alloc().unwrap(),
            simulation_read_only_entries = r.footprint.read_only.len(),
            simulation_read_write_entries = r.footprint.read_write.len(),
            simulation_restored_entries = tx.restored_rw_entry_indices.len(),
            simulation_disk_read_bytes = r.disk_read_bytes,
            simulation_write_bytes = r.write_bytes,
            simulation_output_bytes = tx.contract_events_and_return_value_size,
            simulation_auth_entries = tx.auth.len(),
            simulation_events = tx.contract_events.len(),
            simulation_ttl_changes = ttl.new_live_until_ledger != ttl.old_live_until_ledger,
            simulation_code_rent_entries = changes.len(),
            simulation_code_rent_bytes = rent.new_size_bytes,
            simulation_code_rent_ledger_bytes = u64::from(rent.new_size_bytes) * u64::from(lifetime),
            code_xdr_bytes = xdr.len(),
            code_vm_bytes = vm,
            ledger_sequence = sequence,
            live_until_ledger = ttl.new_live_until_ledger,
            lifetime_ledgers = lifetime,
            n_instructions = c.n_instructions,
            n_functions = c.n_functions,
            n_globals = c.n_globals,
            n_table_entries = c.n_table_entries,
            n_types = c.n_types,
            n_data_segments = c.n_data_segments,
            n_elem_segments = c.n_elem_segments,
            n_imports = c.n_imports,
            n_exports = c.n_exports,
            n_data_segment_bytes = c.n_data_segment_bytes,
        },
    }
}

fn report(input: &str) -> String {
    let mut csv = String::new();
    let mut keys = BTreeSet::new();
    for line in input.lines() {
        let [suite, guest, side, file]: [&str; 4] = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("expected four TSV fields");
        for label in [suite, guest] {
            assert!(
                !label.is_empty()
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            );
        }
        assert!(matches!(side, "rust" | "rattle"));
        assert!(keys.insert((suite, guest, side)), "duplicate module {line}");
        assert!(
            Path::new(file).is_absolute(),
            "expected an absolute module path"
        );
        let row = measure(&fs::read(file).unwrap_or_else(|e| panic!("{file}: {e}")));
        if csv.is_empty() {
            csv.push_str("suite,guest,side,sha256");
            for (field, _) in &row.counters {
                write!(csv, ",{field}").unwrap();
            }
            csv.push('\n');
        }
        write!(csv, "{suite},{guest},{side},{}", row.sha256).unwrap();
        for (_, value) in row.counters {
            write!(csv, ",{value}").unwrap();
        }
        csv.push('\n');
    }
    assert!(!csv.is_empty(), "empty upload inventory");
    csv
}

#[test]
fn upload() {
    match (
        env::var_os("RATTLE_UPLOAD_INPUT"),
        env::var_os("RATTLE_UPLOAD_OUTPUT"),
    ) {
        (Some(input), Some(output)) => {
            let csv = report(&fs::read_to_string(input).unwrap());
            fs::File::create_new(output)
                .unwrap()
                .write_all(csv.as_bytes())
                .unwrap();
        }
        (None, None) => {
            // No report requested. Two independent first uploads of a local
            // module must have identical costs, hashes and fresh lifetimes.
            let module = rattle_soroban::compile_unverified(include_str!(
                "../../../../examples/hello-world/hello.rt"
            ))
            .unwrap();
            assert_eq!(measure(&module.wasm), measure(&module.wasm));
        }
        _ => panic!("set RATTLE_UPLOAD_INPUT and RATTLE_UPLOAD_OUTPUT together"),
    }
}
