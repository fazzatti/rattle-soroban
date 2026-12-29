"""Reconcile archived direct invocation fees with the SDK 30.1.0 test schedule."""

import argparse
import json
import sys
from pathlib import Path

from observations import (
    DIRECT, FORMAT, METRICS, SIDES, SUITES, check, columns, invocation_keys, nat, sha, sheets, table,
)


# soroban-sdk 30.1.0 testutils/cost_estimate.rs (CostEstimate::fee) and
# soroban-env-host 30.0.1 host/invocation_metering.rs (estimate_fees).
# All rates are in stroops. These are local direct invocation estimates.
MAX_I64 = (1 << 63) - 1
MAX_U32 = (1 << 32) - 1
KIB = 1024
TTL_BYTES = 48
WRITE_ENTRY = 2500
WRITE_KIB = 875


def charge(units, rate, increment):
    # The host saturates the product BEFORE rounding up, once per component.
    return (min(MAX_I64, units * rate) + increment - 1) // increment


def estimate(direct):
    for field in DIRECT:
        limit = MAX_I64 if field in ("cpu", "memory") or field.endswith("_ledger_bytes") else MAX_U32
        check(0 <= direct[field] <= limit, f"{field} outside host counter range")

    def rent(kind, denominator):
        bumps = direct[kind + "_entry_rent_bumps"]
        ledger_bytes = direct[kind + "_rent_ledger_bytes"]
        # Both a write-entry charge and a separately rounded TTL byte
        # charge accompany the aggregate rent for each durability.
        return (charge(ledger_bytes, 12_000, KIB * denominator)
                + bumps * WRITE_ENTRY + charge(bumps * TTL_BYTES, WRITE_KIB, KIB))

    writes = direct["writes"]
    fees = {
        "fee_instructions": charge(direct["cpu"], 7, 10_000),
        "fee_disk_read_entries": min(MAX_U32, direct["disk_reads"] + writes) * 1563,
        "fee_write_entries": writes * WRITE_ENTRY,
        "fee_disk_read_bytes": charge(direct["disk_read_bytes"], 447, KIB),
        "fee_write_bytes": charge(direct["write_bytes"], WRITE_KIB, KIB),
        "fee_contract_events": charge(direct["event_bytes"], 5000, KIB),
        "fee_persistent_entry_rent": rent("persistent", 1215),
        "fee_temporary_entry_rent": rent("temporary", 2430),
    }
    fees["fee_total"] = min(MAX_I64, sum(fees.values()))
    return fees


def reconcile(row, context):
    for side in SIDES:
        try:
            direct = {field: nat(row[f"{side}_{field}"]) for field in DIRECT}
            for field, want in estimate(direct).items():
                got = nat(row[f"{side}_{field}"])
                check(got == want, f"{field}: got {got}, expected {want} stroops")
        except ValueError as error:
            raise ValueError(f"{context} {side} {error}") from error


def verify_suite(name, path):
    file = path / sheets(name)[0]
    rows = table(file, invocation_keys(name) + columns(METRICS))
    count = 0
    for count, row in enumerate(rows, 1):
        reconcile(row, f"{file}:{count + 1} {row['method']}")
    return count


def verify(directory):
    manifest = json.loads((directory / "manifest.json").read_text())
    check(manifest["format"] == FORMAT, f"expected a format {FORMAT} report")
    suites = manifest["suites"]
    check(suites and suites.keys() <= SUITES.keys(), "unknown or empty report suites")
    counts = {}
    for name, summary in suites.items():
        sheet = sheets(name)[0]
        path = directory / name
        check(sha((path / sheet).read_bytes()) == summary["files"][sheet],
              f"{name}: changed input {sheet}")
        counts[name] = verify_suite(name, path)
    return counts


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path, help=f"completed format {FORMAT} report directory")
    try:
        for suite, n in verify(parser.parse_args().report).items():
            print(f"{suite}  {n:,} pairs  all 9 local fee fields reconciled on both guests")
    except (OSError, ValueError, KeyError) as exc:
        sys.exit(f"Fee reconciliation failed. {exc}")
