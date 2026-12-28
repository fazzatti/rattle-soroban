//! Per-call SDK meter observations. Each node includes its descendants.
//! Recording a child neither adds to nor subtracts from the root totals.
//! Some subcall deltas are negative, for example after shrinking an entry.
use super::Pair;
use std::fmt::{Debug, Write};

// The host exposes the fields of SubInvocationResources but keeps its
// module private. Read each signed field directly at its inferred type.
macro_rules! fields {
    ($emit:ident $(, $arg:ident)*) => {
        $emit!($($arg),*;
            cpu = instructions,
            memory = mem_bytes,
            memory_reads = memory_read_entries,
            disk_reads = disk_read_entries,
            writes = write_entries,
            write_bytes = write_bytes,
            event_bytes = contract_events_size_bytes,
            disk_read_bytes = disk_read_bytes,
            persistent_rent_ledger_bytes = persistent_rent_ledger_bytes,
            persistent_entry_rent_bumps = persistent_entry_rent_bumps,
            temporary_rent_ledger_bytes = temporary_rent_ledger_bytes,
            temporary_entry_rent_bumps = temporary_entry_rent_bumps,
        )
    };
}

macro_rules! header {
    (; $($name:ident = $field:ident,)+) => {
        concat!(
            "guest,method,success,request_sha256,invocation,path,callee",
            $(",rust_", stringify!($name), ",rattle_", stringify!($name),)+
            "\n"
        )
    };
}

macro_rules! counters {
    ($out:ident, $r:ident, $a:ident; $($name:ident = $field:ident,)+) => {{
        $(write!($out, ",{},{}", $r.resources.$field, $a.resources.$field).unwrap();)+
    }};
}

// MeteringInvocation is also in the host's private module. Use its Eq
// implementation to compare both sides. Escape its entire display label
// for reporting only, without interpreting the format or losing separators.
fn label(invocation: &impl Debug) -> String {
    let mut encoded = String::new();
    for byte in format!("{invocation:?}").bytes() {
        if byte.is_ascii_alphanumeric() || b"._()-".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

// Store the tree on the same spool line as its root. Independent tests may
// run concurrently and repeated requests can observe different ledger state.
pub(super) fn record(pair: &Pair, method: &str) -> String {
    let detail = |g: &crate::Guest| {
        g.env
            .host()
            .get_detailed_last_invocation_resources()
            .expect("SDK invocation metering must be enabled")
    };
    let rust = detail(&pair.rust);
    let rattle = detail(&pair.rattle);
    let mut stack = vec![(String::new(), &rust, &rattle)];
    let mut line = String::new();
    while let Some((path, r, a)) = stack.pop() {
        assert_eq!(
            a.invocation, r.invocation,
            "{}.{method} invocation identity diverged at {path:?}",
            pair.name
        );
        let (left, right) = (&r.sub_call_resources, &a.sub_call_resources);
        assert_eq!(
            left.len(),
            right.len(),
            "{}.{method} subcall count diverged at {path:?}",
            pair.name
        );
        if !path.is_empty() {
            write!(line, "|{path},{}", label(&r.invocation)).unwrap();
            fields!(counters, line, r, a);
        }
        for (i, (reference, actual)) in left.iter().zip(right).enumerate().rev() {
            let child = if path.is_empty() {
                i.to_string()
            } else {
                format!("{path}.{i}")
            };
            stack.push((child, reference, actual));
        }
    }
    line
}

fn parts(line: &str) -> (&str, &str) {
    line.split_once('|').unwrap_or((line, ""))
}

// Sort by the unmodified top-level row first, breaking exact ties with
// the complete tree. The one-based invocation number indexes the data
// rows in invocations.csv, including calls with no children.
pub(super) fn report(rows: &mut [&str]) -> String {
    rows.sort_unstable_by(|x, y| parts(x).cmp(&parts(y)));
    let mut out = String::from(fields!(header));
    for (index, row) in rows.iter_mut().enumerate() {
        let line = *row;
        let (root, children) = parts(line);
        *row = root;
        if children.is_empty() {
            continue;
        }
        // Preserve guest, method, root success and the original request hash.
        let (end, _) = root.match_indices(',').nth(3).expect("missing request key");
        let key = &root[..end];
        for child in children.split('|') {
            writeln!(out, "{key},{},{child}", index + 1).unwrap();
        }
    }
    out
}

#[test]
fn repeated_invocations_keep_distinct_trees_and_signed_deltas() {
    let mut rows = [
        "swap,pay,false,id,21|0,sell,10,9|0.0,refund,-2,-3|1,buy,8,8",
        "swap,pay,false,id,2|0,sell,1,1",
        "swap,pay,false,id,2",
    ];
    let report = report(&mut rows);
    assert_eq!(
        rows,
        [
            "swap,pay,false,id,2",
            "swap,pay,false,id,2",
            "swap,pay,false,id,21"
        ]
    );
    let mut lines = report.lines();
    assert_eq!(lines.next().unwrap().split(',').count(), 7 + 2 * 12);
    assert_eq!(
        lines.collect::<Vec<_>>(),
        [
            "swap,pay,false,id,2,0,sell,1,1",
            "swap,pay,false,id,3,0,sell,10,9",
            "swap,pay,false,id,3,0.0,refund,-2,-3",
            "swap,pay,false,id,3,1,buy,8,8",
        ]
    );
    assert_eq!(label(&"a,|%"), "%22a%2C%7C%25%22");
}
