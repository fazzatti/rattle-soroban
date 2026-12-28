//! One column definition drives all differential reports. Keep the host's
//! invocation meter, recording mode and local fee estimator separate.
use super::{Pair, Simulation};
use crate::Guest;
use std::fmt::Write;

macro_rules! columns {
    ($guest:ident, $tx:ident, $host:ident, $fee:ident;
     $($name:ident = $value:expr),+ $(,)?) => {
        pub(crate) const HEADER: &str = concat!(
            ",request_sha256,ledger_sha256,auth_mode,simulation_success",
            $(",rust_", stringify!($name), ",rattle_", stringify!($name),)+
        );
        fn measure($guest: &Guest, $tx: &Simulation) -> Vec<i128> {
            let cost = $guest.env.cost_estimate();
            let $host = cost.resources();
            let $fee = cost.fee();
            vec![$(($value) as i128),+]
        }
    }
}

// These are all 12 SDK 30.1.0 invocation counters and all 9 fee fields.
// The SDK's fee schedule is a fixed local estimate. Neither host estimates
// nor recording mode constitute an RPC fee quote or an inclusion fee.
columns!(guest, tx, host, fee;
    cpu = host.instructions,
    memory = host.mem_bytes,
    memory_reads = host.memory_read_entries,
    disk_reads = host.disk_read_entries,
    writes = host.write_entries,
    write_bytes = host.write_bytes,
    event_bytes = host.contract_events_size_bytes,
    disk_read_bytes = host.disk_read_bytes,
    simulation_cpu = tx.instructions,
    persistent_rent_ledger_bytes = host.persistent_rent_ledger_bytes,
    persistent_entry_rent_bumps = host.persistent_entry_rent_bumps,
    temporary_rent_ledger_bytes = host.temporary_rent_ledger_bytes,
    temporary_entry_rent_bumps = host.temporary_entry_rent_bumps,
    // Each top-level invocation resets its own host budget. These
    // counters include permitted growth and all child Wasm instances.
    // InvocationResources itself exposes only the metered memory peak.
    wasm_alloc_bytes = guest.charges.wasm.get(),
    // These two test-host counters include the host's post-invocation
    // resource checks. Fees and parity gates use InvocationResources above.
    sdk_cpu = guest.charges.cpu.get(),
    sdk_memory = guest.charges.memory.get(),
    simulation_memory = tx.memory,
    simulation_wasm_alloc_bytes = tx.budget.get_wasm_mem_alloc().unwrap(),
    simulation_read_only_entries = tx.footprint.read_only.len(),
    simulation_read_write_entries = tx.footprint.read_write.len(),
    simulation_restored_entries = tx.footprint.restored.len(),
    simulation_disk_read_bytes = tx.traffic.disk_read_bytes,
    simulation_write_bytes = tx.traffic.write_bytes,
    simulation_output_bytes = tx.traffic.output_bytes,
    simulation_auth_entries = tx.auth.len(),
    simulation_events = tx.events.len(),
    simulation_ttl_changes = tx.changes.values().filter_map(|change| change.ttl.as_ref())
        .filter(|ttl| ttl.new_live_until_ledger != ttl.old_live_until_ledger).count(),
    // The simulation keeps its unnormalized code size for rent, including
    // the parsed module memory charge. Never apply a network rate here.
    simulation_code_rent_entries = tx.rent.code.entries,
    simulation_code_rent_bytes = tx.rent.code.bytes,
    simulation_code_rent_ledger_bytes = tx.rent.code.ledger_bytes,
    simulation_persistent_rent_entries = tx.rent.persistent.entries,
    simulation_persistent_rent_bytes = tx.rent.persistent.bytes,
    simulation_persistent_rent_ledger_bytes = tx.rent.persistent.ledger_bytes,
    simulation_temporary_rent_entries = tx.rent.temporary.entries,
    simulation_temporary_rent_bytes = tx.rent.temporary.bytes,
    simulation_temporary_rent_ledger_bytes = tx.rent.temporary.ledger_bytes,
    fee_total = fee.total,
    fee_instructions = fee.instructions,
    fee_disk_read_entries = fee.disk_read_entries,
    fee_write_entries = fee.write_entries,
    fee_disk_read_bytes = fee.disk_read_bytes,
    fee_write_bytes = fee.write_bytes,
    fee_contract_events = fee.contract_events,
    fee_persistent_entry_rent = fee.persistent_entry_rent,
    fee_temporary_entry_rent = fee.temporary_entry_rent,
);

pub(crate) fn row(pair: &Pair, reference: &Simulation, actual: &Simulation) -> String {
    // Discovering required authorizations can allow simulation to proceed
    // past a rejected direct call. Report both outcomes independently.
    let mut out = format!(
        ",{},{},{},{}",
        reference.request_sha256,
        reference.ledger_sha256,
        reference.auth_mode,
        reference.result.is_ok()
    );
    let rust = measure(&pair.rust, reference);
    let rattle = measure(&pair.rattle, actual);
    for (r, a) in rust.into_iter().zip(rattle) {
        write!(out, ",{r},{a}").unwrap();
    }
    out
}
