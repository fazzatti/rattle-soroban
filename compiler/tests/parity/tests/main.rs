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
mod amounts;
mod apps;
mod arguments;
mod arithmetic;
mod buffer;
mod catalog;
mod clients;
mod controls;
mod cross;
mod diagnostics;
mod factory;
mod fallible;
mod fixed;
mod groups;
mod interface;
mod journal;
mod leases;
mod limits;
mod literals;
mod maps;
mod metrics;
mod nested;
mod payloads;
mod random;
mod records;
mod representations;
mod routing;
mod scalars;
mod sequences;
mod signatures;
mod simulation;
mod state;
#[cfg(feature = "stellar-examples")]
mod stellar;
mod tokens;
mod values;
mod vectors;
mod wide;
mod words;

fn artifacts() -> PathBuf {
    std::env::var_os("RATTLE_PARITY_ARTIFACTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../target/parity"))
}

#[derive(Clone)]
struct Guest {
    env: Env,
    address: Address,
    programs: std::vec::Vec<(ScAddress, Hash)>,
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
            address,
            programs: vec![],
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

    fn call(&self, method: &str, args: &[ScVal]) -> Result<ScVal, Error> {
        self.call_at(&self.address, method, args)
    }

    fn call_at(&self, target: &Address, method: &str, args: &[ScVal]) -> Result<ScVal, Error> {
        let e = &self.env;
        let mut local = Vec::new(e);
        for x in args {
            local.push_back(Val::try_from_val(e, x).unwrap());
        }
        match e.try_invoke_contract::<Val, Error>(target, &Symbol::new(e, method), local) {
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
        compare_state(rattle.state(), rust.state());
        let arguments = arguments::Arguments::from_rust(module);
        Self {
            arguments,
            name,
            rust,
            rattle,
        }
    }

    fn env(&self) -> &Env {
        &self.rust.env
    }

    #[track_caller]
    fn compare(&self, method: &str, args: impl IntoVal<Env, Vec<Val>>) -> Result<ScVal, Error> {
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
        if reference_tx.result.is_ok() && actual_tx.result == reference_tx.result {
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
        metrics::record(self, method, actual.is_ok(), actual_tx, reference_tx);
        actual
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
