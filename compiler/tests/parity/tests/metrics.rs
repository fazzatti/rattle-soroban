//! Keep execution costs separate from semantic equality. These are SDK test
//! host measurements of the last top-level invocation, not network fee quotes.
use super::{
    artifacts,
    simulation::{self, Simulation},
    Pair,
};
use soroban_sdk::xdr::Hash;
use std::{fs, io::Write, path::PathBuf, sync::Mutex};

mod calls;
mod profile;
pub(super) use profile::Direct;
pub(super) mod resources;

pub(super) fn append(dir: &std::path::Path, file: &str, row: std::fmt::Arguments<'_>) {
    static WRITER: Mutex<()> = Mutex::new(());
    let _lock = WRITER.lock().unwrap();
    let mut output = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(file))
        .unwrap();
    writeln!(output, "{row}").unwrap();
}

pub(super) fn record(
    p: &Pair,
    method: &str,
    success: bool,
    actual: Simulation,
    reference: Simulation,
) {
    compare(p, method, success, &actual, &reference, None);
    let Some(dir) = std::env::var_os("RATTLE_PARITY_OBSERVED").map(PathBuf::from) else {
        return;
    };
    let name = p.name;
    profile::record(&dir, p, method, success, &reference, &actual);
    let fields = resources::row(p, &reference, &actual);
    let nested = calls::record(p, method);
    append(
        &dir,
        "calls.csv",
        format_args!("{name},{method},{success}{fields}{nested}"),
    );
    if success {
        fs::write(dir.join(format!("{name}.{method}")), []).unwrap();
    }
}

// Shared upgrades are lifecycle controls. Keep all parity assertions and
// call-tree checks but omit the benchmark, profile and export markers.
pub(super) fn shared(
    p: &Pair,
    method: &str,
    success: bool,
    actual: Simulation,
    reference: Simulation,
    hash: &Hash,
) {
    compare(p, method, success, &actual, &reference, Some(hash));
    // When both sides run the same replacement, even an apparent
    // improvement would indicate a difference in the host setup.
    assert_eq!(
        p.rust.env.cost_estimate().resources(),
        p.rattle.env.cost_estimate().resources(),
        "{}.{method} replacement metering differed",
        p.name
    );
    calls::record(p, method);
}

fn compare(
    p: &Pair,
    method: &str,
    success: bool,
    actual: &Simulation,
    reference: &Simulation,
    replacement: Option<&Hash>,
) {
    for tx in [reference, actual] {
        assert_eq!(
            tx.replacement.as_ref(),
            replacement,
            "{}.{method} unexpected replacement program",
            p.name
        );
    }
    let r = p.rust.env.cost_estimate().resources();
    let a = p.rattle.env.cost_estimate().resources();
    let name = p.name;
    if method == "__check_auth" && p.rust.reopened {
        // The direct host and simulation enforce the same signed
        // entries. A pre-existing code lookup must not count as a
        // new lease. Ledger-byte intervals use different conventions.
        for (guest, tx) in [(&a, actual), (&r, reference)] {
            assert_eq!(success, tx.result.is_ok());
            assert_eq!(tx.rent.code.entries, 0);
            assert_eq!(
                u64::from(guest.persistent_entry_rent_bumps),
                tx.rent.persistent.entries
            );
            assert_eq!(
                u64::from(guest.temporary_entry_rent_bumps),
                tx.rent.temporary.entries
            );
        }
    }
    // A dropped read is not visible in a snapshot of the final state.
    // The number of entries read or written and emitted event size should
    // agree. The backing Wasm size, rent and execution budget can differ.
    assert_eq!(
        (
            a.memory_read_entries,
            a.disk_read_entries,
            a.write_entries,
            actual.non_code_bytes(a.disk_read_bytes, a.write_bytes),
            a.contract_events_size_bytes
        ),
        (
            r.memory_read_entries,
            r.disk_read_entries,
            r.write_entries,
            reference.non_code_bytes(r.disk_read_bytes, r.write_bytes),
            r.contract_events_size_bytes
        ),
        "invocation footprint for {name}.{method} diverged"
    );
    simulation::compare(method, success, actual, reference);
    // Budget guard for the pinned SDK and guest profiles. Check each
    // invocation so a fast common path cannot hide one expensive input.
    for (unit, measured, baseline) in [
        ("host CPU", a.instructions, r.instructions),
        ("host memory", a.mem_bytes, r.mem_bytes),
    ] {
        assert!(
            measured <= baseline,
            "{name}.{method} {unit} on Rattle exceeded the Rust guest ({measured} > {baseline}). {}",
            profile::increases(p)
        );
    }
}

// Generated method suites stream their own rows with an input index.
// Keep exactly one copy per call, even for the large integer matrix.
#[cfg(any(feature = "conversion-methods", feature = "integer-methods"))]
pub(super) fn case(
    p: &Pair,
    method: &str,
    success: bool,
    actual: Simulation,
    reference: Simulation,
) -> String {
    compare(p, method, success, &actual, &reference, None);
    profile::record(&artifacts(), p, method, success, &reference, &actual);
    resources::row(p, &reference, &actual)
}

#[cfg(any(feature = "conversion-methods", feature = "integer-methods"))]
pub(super) fn finish_cases(calls: usize) {
    profile::report(&artifacts(), calls);
}

pub(super) fn report(dir: &std::path::Path) {
    let csv = fs::read_to_string(dir.join("calls.csv")).unwrap();
    let mut rows: Vec<_> = csv.lines().collect();
    let nested = calls::report(&mut rows);
    let failures = rows
        .iter()
        .filter(|r| r.split(',').nth(2) == Some("false"))
        .count();
    let count = rows.len();
    profile::report(dir, count);
    assert!(failures > 0 && count > failures);
    let out = format!(
        "guest,method,success{}\n{}\n",
        resources::HEADER,
        rows.join("\n")
    );
    fs::write(artifacts().join("invocations.csv"), out).unwrap();
    fs::write(artifacts().join("subcalls.csv"), nested).unwrap();
    println!("Matched {count} invocations including {failures} rejections");
}

#[derive(Default)]
pub(super) struct Inventory {
    methods: std::collections::BTreeSet<String>,
    sizes: Vec<String>,
}

impl Inventory {
    pub(super) fn reference(&mut self, name: &str) {
        let rust = fs::read(artifacts().join(format!("rust/reference_{name}.wasm"))).unwrap();
        let rattle = fs::read(artifacts().join(format!("rattle/{name}.wasm"))).unwrap();
        self.include(name, &rust, &rattle);
    }

    pub(super) fn include(&mut self, name: &str, rust: &[u8], rattle: &[u8]) {
        self.sizes
            .push(format!("{name},{},{}", rust.len(), rattle.len()));
        let before = self.methods.len();
        for spec in soroban_spec::read::from_wasm(rust).unwrap() {
            if let soroban_sdk::xdr::ScSpecEntry::FunctionV0(f) = spec {
                let method = f.name.0.to_utf8_string().unwrap();
                // Registration compares state after both constructors run.
                if method != "__constructor" {
                    assert!(self.methods.insert(format!("{name}.{method}")));
                }
            }
        }
        assert!(self.methods.len() > before, "{name} exports no methods");
    }

    pub(super) fn report(self, dir: &std::path::Path) {
        let absent: Vec<_> = self
            .methods
            .iter()
            .filter(|m| !dir.join(m).is_file())
            .collect();
        assert!(absent.is_empty(), "no successful invocation for {absent:?}");
        super::arguments::report(dir, &self.methods);
        println!(
            "{} Rust/Rattle pairs, {} distinct exports exercised",
            self.sizes.len(),
            self.methods.len()
        );
        self.save_sizes();
    }

    pub(super) fn save_sizes(mut self) {
        self.sizes.sort();
        fs::write(
            artifacts().join("sizes.csv"),
            format!("guest,rust_bytes,rattle_bytes\n{}\n", self.sizes.join("\n")),
        )
        .unwrap();
    }
}
