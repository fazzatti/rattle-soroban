//! Keep declared variants separate from method witnesses. Parity tests
//! identify the two address and two invocation-error cases by their observed
//! results. The conversion runner checks the wire discriminants and payloads
//! of the other four enums in both directions on real guest calls.
use std::collections::{BTreeMap, BTreeSet};

pub(super) const WIRED: [&str; 4] = [
    "Context",
    "ContractExecutable",
    "Executable",
    "InvokerContractAuthEntry",
];

fn inventory() -> BTreeMap<&'static str, BTreeSet<&'static str>> {
    include_str!("../sdk-types.tsv")
        .lines()
        .filter_map(|line| {
            let mut columns = line.split('\t');
            let name = columns
                .next()?
                .rsplit('/')
                .next()?
                .strip_prefix("enum.")?
                .strip_suffix(".html")?;
            let labels = columns.nth(1).unwrap().split(',').collect();
            Some((name, labels))
        })
        .collect()
}

pub(super) fn require<'a>(name: &str, labels: impl IntoIterator<Item = &'a str>) {
    let expected = inventory();
    assert_eq!(
        labels.into_iter().collect::<BTreeSet<_>>(),
        expected[name],
        "SDK variants for {name}"
    );
}

#[test]
fn every_wasm_enum_has_an_assigned_runtime_check() {
    let all = inventory();
    assert_eq!(
        all.keys().copied().collect::<BTreeSet<_>>(),
        WIRED
            .into_iter()
            .chain(["AddressPayload", "InvokeError"])
            .collect()
    );
    assert_eq!(all.values().map(BTreeSet::len).sum::<usize>(), 15);
}

#[cfg(feature = "conversion-methods")]
#[derive(Default)]
pub(super) struct Conversions {
    observed: BTreeMap<(String, bool), BTreeSet<String>>,
}

#[cfg(feature = "conversion-methods")]
impl Conversions {
    pub(super) fn record(
        &mut self,
        src: &str,
        dst: &str,
        input: &super::ScVal,
        output: &super::ScVal,
    ) {
        use super::ScVal;
        let (ty, from_val) = match (src, dst) {
            ("Val", ty) => (ty, true),
            (ty, "Val") => (ty, false),
            _ => return,
        };
        if !WIRED.contains(&ty) {
            return;
        }
        assert_eq!(input, output, "enum payload changed on {src} to {dst}");
        let ScVal::Vec(Some(fields)) = output else {
            panic!("expected {ty} enum vector")
        };
        let Some(ScVal::Symbol(case)) = fields.0.first() else {
            panic!("expected {ty} enum symbol")
        };
        self.observed
            .entry((ty.to_owned(), from_val))
            .or_default()
            .insert(case.0.to_utf8_string().unwrap());
    }
    pub(super) fn finish(&self) {
        for ty in WIRED {
            for from_val in [true, false] {
                let cases = &self.observed[&(ty.to_owned(), from_val)];
                require(ty, cases.iter().map(String::as_str));
            }
        }
        println!("Matched all 11 SDK enum discriminants and their complete payloads in both conversion directions");
    }
}
