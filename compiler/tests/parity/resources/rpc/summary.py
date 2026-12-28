"""Summarize a complete frozen set of Soroban RPC comparisons, offline."""

import argparse
import csv
import json
from collections import Counter
from decimal import Decimal, localcontext
from fractions import Fraction
from pathlib import Path
from statistics import mean
from typing import NamedTuple


CORE = {
    "instructions": "instructions (RPC budget)",
    "minResourceFee": "minResourceFee (stroops)",
    "memoryBytes": "memoryBytes",
    "diskReadBytes": "diskReadBytes",
    "writeBytes": "writeBytes",
    "readOnly": "readOnly",
    "readWrite": "readWrite",
}
PREFLIGHT = "stellar-rpc-preflight-v1"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def tsv(path, width):
    with path.open(encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            fields = line.rstrip("\r\n").split("\t")
            require(len(fields) >= width and all(fields[:width]), f"{path.name}:{number} invalid row")
            yield fields


def unique_keys(pairs):
    obj = {}
    for name, value in pairs:
        require(name not in obj, f"duplicate JSON key {name!r}")
        obj[name] = value
    return obj


def preflight_meters(directory):
    path = directory / "network.json"
    if not path.exists():
        return False
    network = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)
    require(isinstance(network, dict), "network.json expected an object")
    if "meterSource" not in network:
        return False
    require(network["meterSource"] == PREFLIGHT, "network.json unsupported meterSource")
    return True


def metrics(row, side, where, metered=False):
    values = row.get(side)
    require(isinstance(values, dict), f"{where} missing {side} measurements")
    for field, value in values.items():
        valid = type(value) is int or isinstance(value, Decimal) and value.is_finite()
        require(field.strip() and valid and value >= 0, f"{where} invalid {side}.{field}")
    if metered:
        for field in ("instructions", "cpuInsns", "memoryBytes"):
            require(field in values, f"{where} missing {side}.{field}")
            require(type(values[field]) is int, f"{where} invalid {side}.{field}")
        require(values["cpuInsns"] <= values["instructions"],
                f"{where} {side}.cpuInsns exceeds {side}.instructions")
    return {k: Fraction(v) for k, v in values.items()}


def load(directory, metered=None):
    if metered is None:
        metered = preflight_meters(directory)
    matched = {}
    for columns in tsv(directory / "pairs.tsv", 1):
        guest = columns[0]
        require(len(columns) == 3 and guest not in matched, f"invalid or duplicate pair {guest!r}")
        matched[guest] = []
    require(matched, "no pairs selected")

    expected = {}
    selected = Counter()
    for guest, method, request, *_ in tsv(directory / "rpc-inputs.tsv", 3):
        key = guest, method
        require(guest in matched, f"unknown input guest {guest!r}")
        require(key not in expected, f"duplicate input method {key!r}")
        expected[key] = request
        selected[guest] += 1
    require(expected, "no paired calls in this capture")

    statuses = Counter()
    ledgers = []
    with (directory / "results.jsonl").open(encoding="utf-8") as f:
        for number, line in enumerate(f, 1):
            where = f"results.jsonl:{number}"
            row = json.loads(line, parse_float=Decimal, object_pairs_hook=unique_keys)
            require(isinstance(row, dict), f"{where} expected an object")
            guest, method = row.get("guest"), row.get("method")
            require(isinstance(guest, str) and isinstance(method, str), f"{where} invalid method")
            key = guest, method
            require(key in expected, f"{where} duplicate or unselected method {key!r}")
            require(row.get("request") == expected.pop(key), f"{where} request differs for {key!r}")
            status = row.get("status")
            require(isinstance(status, str) and status.strip(), f"{where} missing status")
            statuses[status] += 1
            if status == "matched":
                rust = metrics(row, "rust", where, metered)
                rattle = metrics(row, "rattle", where, metered)
                matched[guest].append((method, rust, rattle))
                require(type(row.get("ledger")) is int and row["ledger"] > 0,
                        f"{where} invalid RPC ledger")
                ledgers.append(str(row["ledger"]))
    require(not expected, f"{len(expected)} missing results, first entries {sorted(expected)[:5]}")
    return matched, selected, statuses, ledgers


class Comparison(NamedTuple):
    name: str
    rust: Fraction
    rattle: Fraction

    @property
    def delta(self):
        return self.rattle - self.rust

    @property
    def percent(self):
        return 100 * self.delta / self.rust if self.rust else None

    @property
    def result(self):
        return "win" if self.delta < 0 else "loss" if self.delta > 0 else "tie"


def average(name, rows):
    return Comparison(name, mean(x.rust for x in rows), mean(x.rattle for x in rows))


def number(value):
    if value is None:
        return ""
    if value.denominator == 1:
        return str(value.numerator)
    with localcontext() as ctx:
        ctx.prec = 12
        return str(Decimal(value.numerator) / Decimal(value.denominator))


def percent(value):
    return number(value) + "%" if value is not None else "n/a"


def scores(rows):
    counts = Counter(x.result for x in rows)
    return "/".join(str(counts[k]) for k in ("win", "tie", "loss"))


def largest(rows, attr):
    losses = [x for x in rows if x.delta > 0 and getattr(x, attr) is not None]
    losses.sort(key=lambda x: (-getattr(x, attr), x.name))
    return ", ".join(
        f"{x.name} (+{number(x.delta)}, {percent(x.percent)})" for x in losses[:3]
    ) or "—"


def table(header, rows):
    def render(row):
        cells = (str(x).replace("|", "\\|").replace("\n", " ") for x in row)
        return "| " + " | ".join(cells) + " |"

    return "\n".join([render(header), render(["---"] * len(header)), *map(render, rows)])


def contract_row(label, contracts):
    if not contracts:
        return [label, 0, "unavailable", "unavailable", "n/a", "n/a", 0, 0, 0, "0/0/0"]
    overall = average(label, contracts)
    changes = [x.percent for x in contracts if x.rust]
    return [
        label, len(contracts), number(overall.rust), number(overall.rattle),
        percent(overall.percent), percent(mean(changes) if changes else None), len(changes),
        sum(x.rust == x.rattle == 0 for x in contracts),
        sum(x.rust == 0 and x.rattle > 0 for x in contracts), scores(contracts),
    ]


def summarize(directory):
    metered = preflight_meters(directory)
    groups, selected, statuses, ledgers = load(directory, metered)
    core = CORE.copy()
    provenance = []
    memory_note = "Memory is available only if RPC reports bytes in its cost fields or a Core diagnostic."
    if metered:
        core["cpuInsns"] = "cpuInsns (metered CPU in simulation)"
        core["memoryBytes"] = "memoryBytes (metered memory in simulation)"
        provenance = [
            "## Measurement provenance",
            f"The standalone-only Stellar RPC response extension `{PREFLIGHT}` returns "
            "Soroban’s existing preflight counters for CPU instructions and memory bytes. "
            "Stock Stellar RPC omits these counters. The instruction budget includes "
            "headroom. No measured invocation was submitted or applied.",
        ]
        memory_note = "Every matched method includes both preflight counters on both sides."
    extras = sorted({
        field for rows in groups.values() for _, a, b in rows
        for field in a.keys() | b.keys() if field not in core
    })
    apps = {name for name, source, _ in tsv(directory / "pairs.tsv", 3)
            if source.startswith("examples/")}
    headers = ["Metric", "Contracts", "Rust", "Rattle", "Change of means", "Mean contract change",
               "Positive baselines", "0 → 0", "0 → positive", "Contract W/T/L"]
    summary, app_summary, coverage, regressions, detail = [], [], [], [], []
    for field in [*core, *extras]:
        label = core.get(field, field)
        contracts, methods, records = [], [], []
        rust_only = rattle_only = neither = 0
        for guest in sorted(groups):
            rows = groups[guest]
            pairs = [Comparison(f"{guest}.{m}", a[field], b[field])
                     for m, a, b in rows if field in a and field in b]
            left = sum(field in a for _, a, _ in rows) - len(pairs)
            right = sum(field in b for _, _, b in rows) - len(pairs)
            absent = len(rows) - len(pairs) - left - right
            rust_only += left
            rattle_only += right
            neither += absent
            values = [""] * 5
            if pairs:
                item = average(guest, pairs)
                methods.extend(pairs)
                contracts.append(item)
                values = [number(item.rust), number(item.rattle), number(item.delta),
                          number(item.percent), item.result]
            records.append([guest, field, selected[guest], len(rows), len(pairs),
                            left, right, absent, *values])
        coverage.append([label, len(methods), rust_only, rattle_only, neither, scores(methods)])
        if not contracts and field not in core:
            continue
        detail.extend(records)
        summary.append(contract_row(label, contracts))
        app_summary.append(contract_row(label, [c for c in contracts if c.name in apps]))
        if any(x.delta > 0 for x in methods):
            regressions.append([label, largest(contracts, "delta"), largest(contracts, "percent"),
                                largest(methods, "delta")])

    hits = statuses["matched"]
    parts = [
        "# Soroban RPC resource comparison",
        "These are unsigned invocation simulations on a standalone Stellar network. "
        "Setup transactions and deployments are excluded. Each method uses one existing "
        "input chosen before the network comparison. Ledger state starts at deployment "
        "and simulations do not persist writes. A method that needs prior state can fail.",
        f"{hits}/{sum(selected.values())} selected methods matched. "
        f"{sum(bool(v) for v in groups.values())}/{len(groups)} contracts have a match. "
        f"{sum(bool(v) and len(v) == selected[g] for g, v in groups.items())} contracts matched every selected method. "
        f"{sum(not selected[g] for g in groups)} contracts had no eligible inputs.",
        "Each selected contract and method has exactly one result with the requested identity. "
        "Only the runner’s matched status certifies two independent RPC measurements at the "
        "same ledger with the same normalized outcome. Different methods can use different ledgers. "
        f"{len(ledgers)}/{hits} matched rows recorded the ledger, covering {len(set(ledgers))} distinct ledgers.",
        table(["Status", "Methods", "Use"], [
            [s, n, "included" if s == "matched" else "excluded"] for s, n in sorted(statuses.items())
        ]),
        *provenance,
        "## Equal-weight contract averages",
        "For each metric, first average the matched methods reporting both measurements within "
        "each contract. Then average the contributing contracts equally. The change of means is "
        "100 × (Rattle mean − Rust mean) / Rust mean. The mean contract change averages the "
        "individual percentages over positive Rust baselines only. A zero Rust baseline still "
        "counts in the level averages and comparisons. Lower Rattle usage is a win. "
        "All comparisons use exact inputs before display rounding.",
        table(headers, summary),
        "## Application examples",
        f"{sum(bool(groups[g]) for g in apps)}/{len(apps)} applications contributed "
        f"{sum(len(groups[g]) for g in apps)}/{sum(selected[g] for g in apps)} methods. "
        "This subset includes every pair under `examples/` and uses the same averaging rule. "
        "The overall results above already include these contracts.",
        table(headers, app_summary),
        "## Matched method coverage",
        "Each row partitions all matched methods. Missing fields are never counted as zero. "
        "Extra fields need paired observations to enter the averages. Instructions are "
        "the RPC budget including headroom. The minimum resource fee excludes inclusion fees. "
        f"{memory_note} "
        "Read-only and read-write counts measure ledger keys, including live contracts.",
        table(["Metric", "Both", "Rust only", "Rattle only", "Neither", "Method W/T/L"], coverage),
        "## Largest regressions",
        "Up to three increases per metric, shown as absolute increase and percentage. "
        "The percentage ranking excludes zero baselines. Method increases can remain "
        "even when the average for their contract improves.",
        table(["Metric", "Contracts by increase", "Contracts by percent", "Methods by increase"],
              regressions) if regressions else "No increases in paired measurements.",
        "See [by-contract.csv](by-contract.csv) for method counts and averages per contract. "
        "Blank measurements indicate no paired observations. Blank percentages also cover zero Rust baselines.",
    ]
    with (directory / "by-contract.csv").open("w", encoding="utf-8", newline="") as out:
        writer = csv.writer(out)
        writer.writerow(["guest", "metric", "selectedMethods", "matchedMethods", "pairedMethods",
                         "rustOnly", "rattleOnly", "neither", "rustMean", "rattleMean",
                         "delta", "changePct", "rattleResult"])
        writer.writerows(detail)
    (directory / "report.md").write_text("\n\n".join(parts) + "\n", encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, metavar="DIRECTORY")
    try:
        summarize(parser.parse_args().directory)
    except (ValueError, OSError) as exc:
        parser.error(str(exc))
