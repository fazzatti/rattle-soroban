//! Exercise the public ABI with a single invalid change to a valid call.
//! Reuse the original pre-call ledgers. Simulations cannot mutate the guests.
use super::{artifacts, simulation, Pair};
use soroban_sdk::xdr::{ScSpecEntry, ScVal};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

mod shapes;
mod tags;

type Cases = Vec<Vec<ScVal>>;

pub(super) struct Arguments(RefCell<BTreeMap<String, Cases>>);

impl Arguments {
    pub(super) fn from_rust(wasm: &[u8]) -> Self {
        let mut functions = BTreeMap::new();
        let spec = soroban_spec::read::from_wasm(wasm).unwrap();
        for item in &spec {
            if let ScSpecEntry::FunctionV0(f) = item {
                let method = f.name.0.to_utf8_string().unwrap();
                let cases = f
                    .inputs
                    .iter()
                    .map(|arg| tags::incompatible(&spec, &arg.type_))
                    .collect();
                functions.insert(method, cases);
            }
        }
        Self(RefCell::new(functions))
    }
}

impl Pair {
    pub(super) fn check_arguments(&self, method: &str, inputs: &[ScVal]) {
        // One trial per method and independent fixture, even for long state
        // sequences. Ignore functions on a replacement installed by upgrade.
        let Some(cases) = self.arguments.0.borrow_mut().remove(method) else {
            return;
        };
        assert_eq!(cases.len(), inputs.len());
        let name = self.name;
        let rejects = |values: &[ScVal], change: &str| {
            let reference = self.rust.simulate(&self.rust.address, method, values, None);
            let actual = self
                .rattle
                .simulate(&self.rattle.address, method, values, None);
            let description = format!("{name}.{method} ({change})");
            assert!(
                reference.result.is_err(),
                "{description} was accepted by Rust"
            );
            simulation::compare(&description, false, &actual, &reference);
        };
        let mut altered = inputs.to_vec();
        altered.push(ScVal::Void);
        rejects(&altered, "extra argument");
        altered.pop();
        if let Some((_, shorter)) = inputs.split_last() {
            rejects(shorter, "missing argument");
        }
        let mut typed = 0;
        for (index, replacements) in cases.into_iter().enumerate() {
            for wrong in replacements {
                let change = format!("argument {index} = {wrong:?}");
                altered[index] = wrong;
                rejects(&altered, &change);
                altered[index] = inputs[index].clone();
                typed += 1;
            }
        }
        shapes::check(self, method, inputs);
        if let Some(dir) = std::env::var_os("RATTLE_PARITY_OBSERVED") {
            let arities = 1 + usize::from(!inputs.is_empty());
            let row = format!("{name},{method},{},{typed},{arities}", inputs.len());
            fs::write(Path::new(&dir).join(format!("abi.{name}.{method}")), row).unwrap();
        }
    }
}

pub(super) fn report(dir: &Path, exports: &BTreeSet<String>) {
    shapes::report(dir);
    report_parameters(dir, exports);
}

// A separate suite with exclusively scalar inputs still checks every
// argument mutation and arity. Only compound inputs yield nested shapes.
pub(super) fn report_parameters(dir: &Path, exports: &BTreeSet<String>) {
    let mut rows = vec!["guest,method,parameters,wrong_types,wrong_arities".to_string()];
    let mut count = 0;
    for export in exports {
        // Only the host can invoke this callback. Its tests alter real
        // account credentials and authorization contexts instead.
        if export.ends_with(".__check_auth") {
            continue;
        }
        let row = fs::read_to_string(dir.join(format!("abi.{export}")))
            .unwrap_or_else(|_| panic!("no ABI rejection checks for {export}"));
        count += row
            .split(',')
            .skip(3)
            .map(|n| n.parse::<usize>().unwrap())
            .sum::<usize>();
        rows.push(row);
    }
    println!(
        "Matched {count} invalid argument cases across {} callable methods",
        rows.len() - 1
    );
    fs::write(
        artifacts().join("arguments.csv"),
        format!("{}\n", rows.join("\n")),
    )
    .unwrap();
}
