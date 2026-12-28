//! Differential tests execute two Wasm guests, each in its own Stellar host.
use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Ledger, Snapshot},
    xdr::{
        ContractEvent, ContractEventBody, ContractEventType, ContractExecutable, Hash,
        LedgerEntryData, LedgerKey, ScAddress, ScVal,
    },
    Address, Env, Error, IntoVal, Symbol, TryFromVal, Val, Vec,
};
use std::{fs, path::PathBuf};

mod access;
mod account;
mod alphabet;
mod amounts;
mod apps;
mod arguments;
mod arithmetic;
mod arrays;
mod assembly;
mod asset;
mod awards;
mod backlog;
mod bands;
mod batching;
mod buffer;
mod buffers;
mod builders;
mod catalog;
mod cells;
mod chains;
mod choices;
mod clients;
mod codec;
mod compat;
mod controls;
#[cfg(feature = "conversion-methods")]
mod conversion_methods;
mod coordinates;
mod counters;
mod cross;
mod diagnostics;
mod directory;
mod dispatch;
mod divisors;
mod drafts;
mod duets;
mod editions;
mod eventmaps;
mod extensions;
mod factory;
mod fallible;
mod fields;
mod files;
mod fixed;
mod generics;
mod groups;
mod handoff;
mod indexing;
mod inscriptions;
#[cfg(feature = "integer-methods")]
mod integer_methods;
mod interface;
mod journal;
mod keywords;
mod leases;
mod limits;
mod literals;
mod macros;
mod maps;
mod margins;
mod metrics;
mod modules;
mod mosaic;
mod nested;
mod offcuts;
mod outcomes;
mod parcels;
mod parsing;
mod patterns;
mod payloads;
mod pivots;
mod presence;
mod priority;
mod random;
mod ranking;
mod receivers;
mod records;
mod removal;
mod representations;
mod reservations;
mod revisions;
mod ring;
mod routes;
mod routing;
mod scalars;
mod schemas;
#[cfg(feature = "sdk-projects")]
mod sdk_projects;
mod sdkextras;
mod sequences;
mod signatures;
mod simulation;
mod slices;
mod slots;
mod spans;
mod specs;
mod state;
#[cfg(feature = "stellar-examples")]
mod stellar;
mod streams;
mod tickets;
mod token_tools;
mod tokens;
mod trails;
mod traits;
mod transforms;
mod values;
mod variants;
mod vectors;
mod wallet;
mod wide;
mod windows;
mod words;
mod xdrparts;

fn artifacts() -> PathBuf {
    std::env::var_os("RATTLE_PARITY_ARTIFACTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/parity"))
}

#[derive(Clone)]
struct Guest {
    env: Env,
    charges: metrics::Direct,
    address: Address,
    programs: std::vec::Vec<(ScAddress, Hash)>,
    reopened: bool,
}

impl Guest {
    fn empty() -> Self {
        let env = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        env.ledger().set_sequence_number(100);
        env.ledger().set_timestamp(1_000);
        let address = Address::generate(&env);
        Self {
            env,
            charges: metrics::Direct::default(),
            address,
            programs: vec![],
            reopened: false,
        }
    }

    fn new(wasm: &[u8]) -> Self {
        let mut guest = Self::empty();
        guest.register(&guest.address.clone(), wasm, ());
        guest
    }

    fn register(
        &mut self,
        address: &Address,
        wasm: &[u8],
        args: impl soroban_sdk::ConstructorArgs,
    ) {
        let env = &self.env;
        env.register_at(address, wasm, args);
        let hash = Hash(
            env.crypto()
                .sha256(&soroban_sdk::Bytes::from_slice(env, wasm))
                .to_array(),
        );
        self.programs.push((address.into(), hash));
    }

    // A new transaction can start from the same ledger without inheriting
    // the recording host's sorted map of keys touched in earlier calls. In
    // particular an unused code hash can change how many key comparisons
    // a lookup of a different, identical contract costs on the two hosts.
    fn reload(&mut self) {
        let id = ScAddress::from(&self.address);
        let snapshot = self.env.to_snapshot();
        let mut env = Env::from_snapshot(snapshot.clone());
        env.set_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
        });
        self.address = Address::try_from_val(&env, &id).unwrap();
        assert_eq!(env.to_ledger_snapshot(), snapshot.ledger);
        self.env = env;
        self.charges = metrics::Direct::default();
        self.reopened = true;
    }

    fn registered_hash(&self) -> &Hash {
        let address = ScAddress::from(&self.address);
        let (_, hash) = self
            .programs
            .iter()
            .find(|(id, _)| *id == address)
            .expect("missing original guest registration");
        hash
    }

    fn call(&self, method: &str, args: &[ScVal]) -> Result<ScVal, Error> {
        self.call_at(&self.address, method, args)
    }

    fn call_at(&self, target: &Address, method: &str, args: &[ScVal]) -> Result<ScVal, Error> {
        let e = &self.env;
        let mut local = Vec::new(e);
        for x in args {
            local.push_back(Val::try_from_val(e, x).unwrap());
        }
        let outcome = e.try_invoke_contract::<Val, Error>(target, &Symbol::new(e, method), local);
        // Returning a host object to Rust or taking a snapshot can itself
        // use the host. Preserve the VM charges before doing either.
        self.charges.capture(e);
        match outcome {
            Ok(value) => Ok(ScVal::try_from_val(e, &value.unwrap()).unwrap()),
            Err(error) => Err(error.unwrap()),
        }
    }

    // Normalize only the old program descriptor from the guest's own
    // system upgrade. Preserve the new target and all user events.
    fn normalize_event(&self, event: &mut ContractEvent) {
        for (address, original) in &self.programs {
            if event.type_ != ContractEventType::System
                || event.contract_id.clone().map(ScAddress::Contract).as_ref() != Some(address)
            {
                continue;
            }
            let ContractEventBody::V0(body) = &mut event.body;
            let [ScVal::Symbol(action), ScVal::Vec(Some(old)), _] = body.topics.as_slice() else {
                continue;
            };
            let [ScVal::Symbol(kind), ScVal::Bytes(hash)] = old.0.as_slice() else {
                continue;
            };
            if action.0.as_slice() == b"executable_update"
                && kind.0.as_slice() == b"Wasm"
                && hash.0.as_slice() == original.0
            {
                let mut topics = body.topics.to_vec();
                topics[1] = ScVal::Void;
                body.topics = topics.try_into().unwrap();
            }
        }
    }

    fn normalize_entry(&self, key: &mut LedgerKey, data: &mut LedgerEntryData) {
        for (index, (address, original)) in self.programs.iter().enumerate() {
            match (&mut *key, &mut *data) {
                (LedgerKey::ContractCode(k), LedgerEntryData::ContractCode(c))
                    if &k.hash == original && &c.hash == original =>
                {
                    // Distinct identities keep lifetimes of the application
                    // and its companion contracts individually observable.
                    k.hash = Hash([u8::try_from(index).unwrap(); 32]);
                    *c = Default::default();
                }
                (_, LedgerEntryData::ContractData(data))
                    if &data.contract == address
                        && data.key == ScVal::LedgerKeyContractInstance =>
                {
                    if let ScVal::ContractInstance(instance) = &mut data.val {
                        if instance.executable == ContractExecutable::Wasm(original.clone()) {
                            instance.executable = ContractExecutable::default();
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn state(&self) -> Snapshot {
        let mut state = self.env.to_snapshot();
        for item in &mut state.events.0 {
            self.normalize_event(&mut item.event);
        }
        for (key, (entry, _)) in &mut state.ledger.ledger_entries {
            self.normalize_entry(key, &mut entry.data);
        }
        state
            .ledger
            .ledger_entries
            .sort_unstable_by(|a, b| a.0.cmp(&b.0));
        state
    }
}

struct Pair {
    arguments: arguments::Arguments,
    name: &'static str,
    rust: Guest,
    rattle: Guest,
}

fn compare_state(actual: Snapshot, reference: Snapshot) {
    assert_eq!(actual.events, reference.events, "event history diverged");
    assert_eq!(actual.auth, reference.auth, "authorization trees diverged");
    assert_eq!(actual.ledger, reference.ledger, "ledger state diverged");
}

impl Pair {
    fn new(name: &'static str) -> Self {
        let rust = fs::read(artifacts().join(format!("rust/reference_{name}.wasm"))).unwrap();
        let rattle = fs::read(artifacts().join(format!("rattle/{name}.wasm"))).unwrap();
        Self::from_wasm(name, &rust, &rattle)
    }

    fn compare_interfaces(name: &str, rust: &[u8], rattle: &[u8]) {
        assert_ne!(rust, rattle, "the same artifact was supplied twice");
        let interface = |wasm: &[u8]| {
            let mut spec = soroban_spec::read::from_wasm(wasm).unwrap();
            spec.sort();
            spec
        };
        assert_eq!(interface(rattle), interface(rust), "{name} ABI diverged");
        interface::metadata(name, rust, rattle);
    }

    fn from_wasm(name: &'static str, rust: &[u8], rattle: &[u8]) -> Self {
        Self::compare_interfaces(name, rust, rattle);
        Self::registered(name, rust, Guest::new(rust), Guest::new(rattle))
    }

    fn registered(name: &'static str, module: &[u8], rust: Guest, rattle: Guest) -> Self {
        assert_eq!(rust.address, rattle.address);
        assert_ne!(
            rust.registered_hash(),
            rattle.registered_hash(),
            "registered the same program on both sides"
        );
        compare_state(rattle.state(), rust.state());
        let arguments = arguments::Arguments::from_rust(module);
        Self {
            arguments,
            name,
            rust,
            rattle,
        }
    }

    // Only call between transactions, after checking the complete state,
    // events and auth of the previous one. The caller sets the new auth.
    fn reload_ledger(&mut self) {
        compare_state(self.rattle.state(), self.rust.state());
        self.rust.reload();
        self.rattle.reload();
        compare_state(self.rattle.state(), self.rust.state());
    }

    fn env(&self) -> &Env {
        &self.rust.env
    }

    #[track_caller]
    fn compare(&self, method: &str, args: impl IntoVal<Env, Vec<Val>>) -> Result<ScVal, Error> {
        self.compare_program(method, args, None)
    }

    #[track_caller]
    fn compare_program(
        &self,
        method: &str,
        args: impl IntoVal<Env, Vec<Val>>,
        replacement: Option<Hash>,
    ) -> Result<ScVal, Error> {
        let e = self.env();
        let inputs: std::vec::Vec<_> = args
            .into_val(e)
            .iter()
            .map(|v| ScVal::try_from_val(e, &v).unwrap())
            .collect();
        let reference_tx = self
            .rust
            .simulate(&self.rust.address, method, &inputs, None);
        let actual_tx = self
            .rattle
            .simulate(&self.rattle.address, method, &inputs, None);
        if replacement.is_none()
            && reference_tx.result.is_ok()
            && actual_tx.result == reference_tx.result
        {
            self.check_arguments(method, &inputs);
        }
        let reference = self.rust.call(method, &inputs);
        let actual = self.rattle.call(method, &inputs);
        assert_eq!(
            actual, reference,
            "{}.{method}{inputs:?} returned different XDR or error",
            self.name
        );
        compare_state(self.rattle.state(), self.rust.state());
        if let Some(hash) = replacement {
            metrics::shared(self, method, actual.is_ok(), actual_tx, reference_tx, &hash);
        } else {
            // Preserve existing fixture inputs for independent RPC replay.
            // Only the input XDR and request identity are exported.
            if let Some(dir) = std::env::var_os("RATTLE_PARITY_INPUTS")
                .filter(|_| actual.is_ok() && reference_tx.result.is_ok())
            {
                use soroban_sdk::xdr::{Limits, WriteXdr};
                use std::fmt::Write;
                let mut row = format!("{}\t{method}\t{}", self.name, reference_tx.request_sha256);
                for arg in &inputs {
                    row.push('\t');
                    for b in arg.to_xdr(Limits::none()).unwrap() {
                        write!(row, "{b:02x}").unwrap();
                    }
                }
                metrics::append(
                    std::path::Path::new(&dir),
                    "candidates.tsv",
                    format_args!("{row}"),
                );
            }
            metrics::record(self, method, actual.is_ok(), actual_tx, reference_tx);
        }
        actual
    }

    // Both ledgers now execute the very same uploaded program. Check the
    // transition without crediting the original guest for this invocation.
    #[track_caller]
    fn replacement_returns(
        &self,
        hash: &soroban_sdk::BytesN<32>,
        method: &str,
        args: impl IntoVal<Env, Vec<Val>>,
        expected: impl IntoVal<Env, Val>,
    ) {
        let e = self.env();
        let expected = ScVal::try_from_val(e, &expected.into_val(e)).unwrap();
        assert_eq!(
            self.compare_program(method, args, Some(Hash(hash.to_array()))),
            Ok(expected),
            "unexpected replacement {method} result"
        );
    }

    #[track_caller]
    fn rejects(&self, method: &str, args: impl IntoVal<Env, Vec<Val>>) {
        self.compare(method, args)
            .expect_err("both guests must fail");
    }

    #[track_caller]
    fn returns(
        &self,
        method: &str,
        args: impl IntoVal<Env, Vec<Val>>,
        expected: impl IntoVal<Env, Val>,
    ) {
        let e = self.env();
        let expected = ScVal::try_from_val(e, &expected.into_val(e)).unwrap();
        assert_eq!(
            self.compare(method, args),
            Ok(expected),
            "unexpected {method} result"
        );
    }
}
