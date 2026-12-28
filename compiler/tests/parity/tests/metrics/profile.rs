//! Preserve both sides of direct and recording-mode metering, including cost types
//! charged on only one guest. Stream to disk while libtest runs concurrent
//! cases. Collapse repeated samples when the suite checks its inventory.
use super::{append, artifacts, Pair, Simulation};
use soroban_env_host::budget::CostTracker;
use soroban_sdk::xdr::ContractCostType;
use soroban_sdk::Env;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    io::{BufRead, BufReader, BufWriter, Write as _},
    path::Path,
};

const SPOOL: &str = "host-counters.tmp";

// A clone of Budget shares the host counters. Copy the numbers at the
// end of each top-level invocation, before the result is converted to XDR.
#[derive(Default, Clone)]
pub(crate) struct Direct {
    trackers: RefCell<Vec<CostTracker>>,
    pub(crate) cpu: Cell<u64>,
    pub(crate) memory: Cell<u64>,
    pub(crate) wasm: Cell<u64>,
}

impl Direct {
    pub(crate) fn capture(&self, env: &Env) {
        let budget = env.host().budget_cloned();
        // SDK 30.1.0 checks individual ledger keys and entries *after*
        // snapshotting InvocationResources. Those XDR charges are part of
        // Budget here. Never use this total to estimate an invocation fee.
        self.cpu.set(budget.get_cpu_insns_consumed().unwrap());
        self.memory.set(budget.get_mem_bytes_consumed().unwrap());
        self.wasm.set(budget.get_wasm_mem_alloc().unwrap());
        let mut trackers = self.trackers.borrow_mut();
        trackers.clear();
        for ty in ContractCostType::variants() {
            trackers.push(budget.get_tracker(ty).unwrap());
        }
    }

    fn snapshot(&self, env: &Env) -> Vec<CostTracker> {
        let counters = self.trackers.take();
        assert_eq!(counters.len(), ContractCostType::variants().len());
        let cpu = counters.iter().map(|cost| cost.cpu).sum::<u64>();
        assert_eq!(cpu, self.cpu.get(), "incomplete SDK test host CPU profile");
        let invocation = env.cost_estimate().resources();
        assert!(cpu >= u64::try_from(invocation.instructions).unwrap());
        assert!(self.memory.get() >= u64::try_from(invocation.mem_bytes).unwrap());
        assert!(counters.iter().map(|cost| cost.mem).sum::<u64>() >= self.memory.get());
        counters
    }
}

#[test]
fn sdk_profiles_end_before_host_side_conversion_and_do_not_accumulate() {
    use soroban_sdk::xdr::ScVal;
    let pair = Pair::new("arithmetic");
    for g in [&pair.rust, &pair.rattle] {
        // This tuple result must be decoded in the test host.
        assert!(matches!(
            g.call("widen", &[ScVal::I32(-1)]),
            Ok(ScVal::Vec(Some(_)))
        ));
        let first = g.charges.snapshot(&g.env);
        assert!(first.iter().any(|charge| charge.iterations > 0));
        assert!(g.charges.trackers.borrow().is_empty());
        assert!(g
            .call("remainder", &[ScVal::I64(7), ScVal::I64(0)])
            .is_err());
        let rejected = g.charges.snapshot(&g.env);
        assert_ne!(first, rejected);
    }
}

#[test]
#[should_panic(expected = "incomplete SDK test host CPU profile")]
fn one_extra_instruction_in_one_tracker_is_detected() {
    use soroban_sdk::xdr::ScVal;
    let g = Pair::new("arithmetic").rust;
    assert_eq!(g.call("low", &[ScVal::U64(23)]), Ok(ScVal::U32(23)));
    g.charges.trackers.borrow_mut()[0].cpu += 1;
    g.charges.snapshot(&g.env);
}

// Before the normal spool is written, explain which SDK charge
// categories increased. These diagnostics include post-call XDR work.
pub(super) fn increases(pair: &Pair) -> String {
    let a = pair.rattle.charges.trackers.borrow();
    let r = pair.rust.charges.trackers.borrow();
    let mut result = String::from("Additional SDK charges");
    for ((kind, x), y) in ContractCostType::variants()
        .into_iter()
        .zip(a.iter())
        .zip(r.iter())
    {
        if x.cpu > y.cpu || x.mem > y.mem {
            write!(
                result,
                " {} (+{} CPU, +{} memory)",
                kind.name(),
                x.cpu.saturating_sub(y.cpu),
                x.mem.saturating_sub(y.mem)
            )
            .unwrap();
        }
    }
    result
}

pub(super) fn record(
    dir: &Path,
    pair: &Pair,
    method: &str,
    success: bool,
    reference: &Simulation,
    actual: &Simulation,
) {
    let name = pair.name;
    let mut line = format!(
        "{name},{method},{success},{},{}",
        reference.auth_mode,
        reference.result.is_ok()
    );
    let rust = pair.rust.charges.snapshot(&pair.rust.env);
    let rattle = pair.rattle.charges.snapshot(&pair.rattle.env);
    for (i, ty) in ContractCostType::variants().into_iter().enumerate() {
        for (meter, r, a) in [
            ("sdk", rust[i], rattle[i]),
            (
                "simulation",
                reference.budget.get_tracker(ty).unwrap(),
                actual.budget.get_tracker(ty).unwrap(),
            ),
        ] {
            if r.iterations == 0 && a.iterations == 0 {
                continue;
            }
            write!(
                line,
                "|{meter},{},{},{},{},{},{},{},{},{}",
                ty.name(),
                r.cpu,
                a.cpu,
                r.mem,
                a.mem,
                r.iterations,
                a.iterations,
                r.inputs.unwrap_or_default(),
                a.inputs.unwrap_or_default()
            )
            .unwrap();
        }
    }
    append(dir, SPOOL, format_args!("{line}"));
}

pub(super) fn report(dir: &Path, calls: usize) {
    let path = dir.join(SPOOL);
    let input = BufReader::new(fs::File::open(&path).unwrap());
    let mut counts = BTreeMap::<String, usize>::new();
    let mut totals = BTreeMap::<(String, String), [u128; 8]>::new();
    for row in input.lines() {
        let row = row.unwrap();
        let mut groups = row.split('|');
        let key = groups.next().unwrap();
        *counts.entry(key.to_owned()).or_default() += 1;
        for group in groups {
            let mut fields = group.split(',');
            let meter = fields.next().unwrap();
            let ty = fields.next().unwrap();
            let sum = totals
                .entry((key.to_owned(), format!("{meter},{ty}")))
                .or_default();
            for field in sum {
                *field += fields.next().unwrap().parse::<u128>().unwrap();
            }
            assert!(fields.next().is_none());
        }
    }
    assert_eq!(counts.values().sum::<usize>(), calls);
    let mut out = BufWriter::new(fs::File::create(artifacts().join("costs.csv")).unwrap());
    writeln!(out,"guest,method,success,auth_mode,simulation_success,meter,cost_type,calls,rust_cpu,rattle_cpu,rust_memory,rattle_memory,rust_iterations,rattle_iterations,rust_inputs,rattle_inputs").unwrap();
    for ((key, ty), sum) in totals {
        write!(out, "{key},{ty},{}", counts[&key]).unwrap();
        for n in sum {
            write!(out, ",{n}").unwrap();
        }
        writeln!(out).unwrap();
    }
    out.flush().unwrap();
    fs::remove_file(path).unwrap();
}
