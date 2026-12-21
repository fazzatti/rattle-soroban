//! Keep the outer XDR type correct, but change one element, field or length.
//! SDK containers may be lazy. Only the reference decides if the new value
//! is valid. Eager rejection is itself a compatibility defect.
use super::{artifacts, simulation, Pair};
use soroban_sdk::xdr::{ScMap, ScMapEntry, ScVal, ScVec};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

fn edits(input: &ScVal, depth: usize) -> BTreeSet<ScVal> {
    let mut changes = BTreeSet::new();
    if depth > 0 {
        changes.insert(ScVal::Void);
        changes.insert(ScVal::Bool(false));
    }
    // Bound both recursion and fan-out for large SDK collections.
    if depth < 3 {
        match input {
            ScVal::Vec(Some(list)) => {
                let wrap = |values: Vec<ScVal>| ScVal::Vec(Some(ScVec(values.try_into().unwrap())));
                let mut longer = list.0.to_vec();
                longer.push(ScVal::Void);
                changes.insert(wrap(longer));
                for (i, value) in list.0.iter().enumerate().take(8) {
                    let mut shorter = list.0.to_vec();
                    shorter.remove(i);
                    changes.insert(wrap(shorter));
                    for item in edits(value, depth + 1) {
                        let mut modified = list.0.to_vec();
                        modified[i] = item;
                        changes.insert(wrap(modified));
                    }
                }
            }
            ScVal::Map(Some(map)) => {
                let wrap =
                    |entries: Vec<ScMapEntry>| ScVal::Map(Some(ScMap(entries.try_into().unwrap())));
                for (i, entry) in map.0.iter().enumerate().take(8) {
                    let mut shorter = map.0.to_vec();
                    shorter.remove(i);
                    changes.insert(wrap(shorter));
                    for item in edits(&entry.val, depth + 1) {
                        let mut modified = map.0.to_vec();
                        modified[i].val = item;
                        changes.insert(wrap(modified));
                    }
                }
                // Singletons stay correctly ordered regardless of the key.
                changes.insert(wrap(vec![ScMapEntry {
                    key: ScVal::U32(0),
                    val: ScVal::Void,
                }]));
            }
            _ => {}
        }
    }
    changes.remove(input);
    changes
}

pub(super) fn check(pair: &Pair, method: &str, inputs: &[ScVal]) {
    let name = pair.name;
    let mut altered = inputs.to_vec();
    let mut passed = 0;
    let mut rejected = 0;
    for (index, original) in inputs.iter().enumerate() {
        for variant in edits(original, 0) {
            altered[index] = variant;
            let reference = pair
                .rust
                .simulate(&pair.rust.address, method, &altered, None);
            let actual = pair
                .rattle
                .simulate(&pair.rattle.address, method, &altered, None);
            let description = format!(
                "{name}.{method} (nested argument {index} = {:?})",
                altered[index]
            );
            simulation::compare(&description, false, &actual, &reference);
            if reference.result.is_ok() {
                passed += 1;
            } else {
                rejected += 1;
            }
            altered[index] = original.clone();
        }
    }
    if passed + rejected != 0 {
        if let Some(dir) = std::env::var_os("RATTLE_PARITY_OBSERVED") {
            super::super::metrics::append(
                Path::new(&dir),
                "shapes.csv",
                format_args!("{name},{method},{passed},{rejected}"),
            );
        }
    }
}

pub(super) fn report(dir: &Path) {
    let csv = fs::read_to_string(dir.join("shapes.csv")).unwrap();
    let mut totals = BTreeMap::<&str, (usize, usize)>::new();
    let mut accepted = 0;
    let mut rejected = 0;
    for line in csv.lines() {
        let (guest_method_and_count, no) = line.rsplit_once(',').unwrap();
        let (guest_method, yes) = guest_method_and_count.rsplit_once(',').unwrap();
        let count = totals.entry(guest_method).or_default();
        count.0 += yes.parse::<usize>().unwrap();
        count.1 += no.parse::<usize>().unwrap();
    }
    let mut rows = vec!["guest,method,accepted,rejected".to_string()];
    for (method, (yes, no)) in totals {
        rows.push(format!("{method},{yes},{no}"));
        accepted += yes;
        rejected += no;
    }
    assert!(accepted > 0 && rejected > 0);
    println!(
        "Matched nested inputs on {} methods ({accepted} accepted, {rejected} rejected)",
        rows.len() - 1
    );
    fs::write(
        artifacts().join("shapes.csv"),
        format!("{}\n", rows.join("\n")),
    )
    .unwrap();
}
