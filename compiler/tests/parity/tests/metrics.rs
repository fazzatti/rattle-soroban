//! Keep execution costs separate from semantic equality. These are SDK test
//! host measurements of the last top-level invocation, not network fee quotes.
use super::{
    artifacts,
    simulation::{self, Simulation},
    Pair,
};
use std::{fs, io::Write, path::PathBuf, sync::Mutex};

const HEADER: &str = "guest,method,success,rust_cpu,rattle_cpu,rust_memory,rattle_memory,rust_memory_reads,rattle_memory_reads,rust_disk_reads,rattle_disk_reads,rust_writes,rattle_writes,rust_write_bytes,rattle_write_bytes,rust_event_bytes,rattle_event_bytes,rust_disk_read_bytes,rattle_disk_read_bytes,rust_simulation_cpu,rattle_simulation_cpu";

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
    let r = p.rust.env.cost_estimate().resources();
    let a = p.rattle.env.cost_estimate().resources();
    let name = p.name;
    // A dropped read is not visible in a snapshot of the final state.
    // The number of entries read or written and emitted event size should
    // agree. The backing Wasm size, rent and execution budget can differ.
    assert_eq!(
        (
            a.memory_read_entries,
            a.disk_read_entries,
            a.write_entries,
            a.disk_read_bytes,
            a.write_bytes,
            a.contract_events_size_bytes
        ),
        (
            r.memory_read_entries,
            r.disk_read_entries,
            r.write_entries,
            r.disk_read_bytes,
            r.write_bytes,
            r.contract_events_size_bytes
        ),
        "invocation footprint for {name}.{method} diverged"
    );
    simulation::compare(method, success, &actual, &reference);
    // Budget guard for the pinned SDK and guest profiles. Check each
    // invocation so a fast common path cannot hide one expensive input.
    for (unit, measured, baseline) in [
        ("host CPU", a.instructions, r.instructions),
        ("host memory", a.mem_bytes, r.mem_bytes),
    ] {
        assert!(
            measured <= baseline,
            "{name}.{method} {unit} on Rattle exceeded the Rust guest ({measured} > {baseline})"
        );
    }
    let Some(dir) = std::env::var_os("RATTLE_PARITY_OBSERVED").map(PathBuf::from) else {
        return;
    };
    append(
        &dir,
        "calls.csv",
        format_args!(
            "{name},{method},{success},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            r.instructions,
            a.instructions,
            r.mem_bytes,
            a.mem_bytes,
            r.memory_read_entries,
            a.memory_read_entries,
            r.disk_read_entries,
            a.disk_read_entries,
            r.write_entries,
            a.write_entries,
            r.write_bytes,
            a.write_bytes,
            r.contract_events_size_bytes,
            a.contract_events_size_bytes,
            r.disk_read_bytes,
            a.disk_read_bytes,
            reference.instructions,
            actual.instructions
        ),
    );
    if success {
        fs::write(dir.join(format!("{name}.{method}")), []).unwrap();
    }
}

pub(super) fn report(dir: &std::path::Path) {
    let csv = fs::read_to_string(dir.join("calls.csv")).unwrap();
    let mut rows: Vec<_> = csv.lines().collect();
    rows.sort_unstable();
    let failures = rows
        .iter()
        .filter(|r| r.split(',').nth(2) == Some("false"))
        .count();
    let count = rows.len();
    assert!(failures > 0 && count > failures);
    let out = format!("{HEADER}\n{}\n", rows.join("\n"));
    fs::write(artifacts().join("invocations.csv"), out).unwrap();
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

    pub(super) fn report(mut self, dir: &std::path::Path) {
        let absent: Vec<_> = self
            .methods
            .iter()
            .filter(|m| !dir.join(m).is_file())
            .collect();
        assert!(absent.is_empty(), "no successful invocation for {absent:?}");
        super::arguments::report(dir, &self.methods);
        self.sizes.sort();
        println!(
            "{} Rust/Rattle pairs, {} distinct exports exercised",
            self.sizes.len(),
            self.methods.len()
        );
        fs::write(
            artifacts().join("sizes.csv"),
            format!("guest,rust_bytes,rattle_bytes\n{}\n", self.sizes.join("\n")),
        )
        .unwrap();
    }
}
