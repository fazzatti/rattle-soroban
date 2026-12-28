"""Compare ten rounds of applied SEP-41 Testnet calls from a decoded rows.jsonl."""

import argparse
import base64
import binascii
import csv
import json
import re
from fractions import Fraction
from pathlib import Path
from statistics import mean, median


METHODS = (
    "allowance", "approve", "balance", "transfer", "transfer_from",
    "burn", "burn_from", "decimals", "name", "symbol",
)
SIDES = ("rust", "rattle")
ROUNDS = range(1, 11)
APPLIED = ("feeCharged", "resourceFee", "cpu_insn", "mem_byte")
FEES = ("inclusionFee", "nonRefundableFee", "refundableFee", "rentFee")
BUDGETS = ("budgetInstructions", "budgetResourceFee")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique(pairs):
    obj = {}
    for key, value in pairs:
        require(key not in obj, f"duplicate JSON field {key!r}")
        obj[key] = value
    return obj


def public_key(text):
    if not isinstance(text, str) or not re.fullmatch(r"G[A-Z2-7]{55}", text):
        return False
    raw = base64.b32decode(text)
    return raw[0] == (6 << 3) and binascii.crc_hqx(raw[:-2], 0) == int.from_bytes(raw[-2:], "little")


def return_value(text):
    # The receipt decoder checks the SCVal. Require canonical, word-aligned
    # base64 here so matching empty or malformed strings cannot pass.
    if not isinstance(text, str) or not text:
        return False
    try:
        raw = base64.b64decode(text, validate=True)
    except (binascii.Error, ValueError):
        return False
    return len(raw) % 4 == 0 and base64.b64encode(raw).decode() == text


def validate_metrics(values):
    require(isinstance(values, dict), "missing metrics object")
    for key in (*APPLIED, "budgetInstructions"):
        require(key in values, f"missing required metric {key}")
    for key, value in values.items():
        require(key.strip() and type(value) is int and value >= 0, f"invalid metric {key!r}")
    require(values["cpu_insn"] <= values["budgetInstructions"], "CPU exceeds instruction budget")
    require(values["resourceFee"] <= values["feeCharged"], "resourceFee exceeds feeCharged")
    if "budgetResourceFee" in values:
        require(values["resourceFee"] <= values["budgetResourceFee"], "resource fee exceeds budget")
    if "inclusionFee" in values:
        require(values["feeCharged"] == values["inclusionFee"] + values["resourceFee"],
                "feeCharged disagrees with inclusionFee and resourceFee")
    if "nonRefundableFee" in values and "refundableFee" in values:
        require(values["resourceFee"] == values["nonRefundableFee"] + values["refundableFee"],
                "resourceFee disagrees with nonRefundableFee and refundableFee")


def validate(row):
    require(isinstance(row, dict), "expected an object")
    require(row.get("side") in SIDES, "unknown side")
    require(row.get("method") in METHODS, f"unknown method {row.get('method')!r}")
    require(type(row.get("round")) is int and row["round"] in ROUNDS, "invalid round")
    require(type(row.get("ledger")) is int and row["ledger"] > 0, "invalid ledger")
    require(isinstance(row.get("hash"), str) and re.fullmatch(r"[0-9a-f]{64}", row["hash"]),
            "invalid transaction hash")
    require(public_key(row.get("signer")), "invalid signer")
    require(return_value(row.get("result")), "invalid return XDR")
    for field in ("args", "events"):
        require(isinstance(row.get(field), list) and all(isinstance(v, str) for v in row[field]),
                f"invalid {field}")
    validate_metrics(row.get("metrics"))


def load(path):
    rows, hashes, fields = {}, set(), set()
    with path.open(encoding="utf-8") as f:
        for line, raw in enumerate(f, 1):
            try:
                row = json.loads(raw, object_pairs_hook=unique)
                validate(row)
                key = row["method"], row["round"], row["side"]
                require(key not in rows, f"duplicate invocation {key}")
                require(row["hash"] not in hashes, "duplicate transaction hash")
                hashes.add(row["hash"])
                rows[key] = row
                fields.update(row["metrics"])
            except ValueError as exc:
                raise ValueError(f"{path.name}:{line} {exc}") from exc

    groups = {method: [] for method in METHODS}
    for method in METHODS:
        for number in ROUNDS:
            for side in SIDES:
                key = method, number, side
                require(key in rows, f"missing invocation {key}")
                missing = fields - rows[key]["metrics"].keys()
                require(not missing, f"{key} missing metrics {sorted(missing)}")
            rust, rattle = (rows[method, number, side] for side in SIDES)
            for field in ("args", "signer", "result", "events"):
                require(rust[field] == rattle[field], f"{method} round {number} differs in {field}")
            groups[method].append((rust, rattle))
    return groups, fields


def statistics(pairs, field):
    values = [(a["metrics"][field], b["metrics"][field]) for a, b in pairs]
    rust, rattle = map(sum, zip(*values))
    deltas = [b - a for a, b in values]
    return dict(
        pairs=len(values), rustTotal=rust, rattleTotal=rattle, deltaTotal=rattle - rust,
        changePct=Fraction(100 * (rattle - rust), rust) if rust else None,
        rustMean=Fraction(rust, len(values)), rattleMean=Fraction(rattle, len(values)),
        deltaMin=min(deltas), deltaMedian=median(list(map(Fraction, deltas))), deltaMax=max(deltas),
        lower=sum(d < 0 for d in deltas), equal=deltas.count(0), higher=sum(d > 0 for d in deltas),
        zeroToZero=sum(a == b == 0 for a, b in values),
        zeroToPositive=sum(a == 0 < b for a, b in values),
    )


def compare(groups, fields):
    pairs = [pair for group in groups.values() for pair in group]
    ledgers = [row["ledger"] for pair in pairs for row in pair]
    gaps = [abs(a["ledger"] - b["ledger"]) for a, b in pairs]
    overview = dict(network="Testnet", methods=len(groups), rounds=len(ROUNDS),
                    pairs=len(pairs), transactions=len(ledgers),
                    firstLedger=min(ledgers), lastLedger=max(ledgers),
                    sameLedgerPairs=gaps.count(0), maxLedgerGap=max(gaps), metrics={})
    methods = {name: {} for name in groups}
    for field in sorted(fields):
        total = statistics(pairs, field)
        for name, group in groups.items():
            methods[name][field] = statistics(group, field)
        stats = [m[field] for m in methods.values()]
        changes = [s["changePct"] for s in stats if s["rustTotal"]]
        total.update(
            meanMethodChangePct=mean(changes) if changes else None,
            positiveRustMethods=len(changes),
            zeroToZeroMethods=sum(s["rustTotal"] == s["rattleTotal"] == 0 for s in stats),
            zeroToPositiveMethods=sum(s["rustTotal"] == 0 < s["rattleTotal"] for s in stats),
        )
        overview["metrics"][field] = total
    return overview, methods


def number(value):
    # Keep totals and comparisons exact until rendering the final files.
    if isinstance(value, Fraction):
        return value.numerator if value.denominator == 1 else float(value)
    return value


def pct(value):
    return "n/a" if value is None else f"{float(value):+.5g}%"


def table(header, rows):
    def render(row):
        return "| " + " | ".join(str(x).replace("|", "\\|").replace("\n", " ") for x in row) + " |"

    return "\n".join([render(header), render(["---"] * len(header)), *map(render, rows)])


def report(info, methods):
    totals = info["metrics"]
    parts = [
        "# SEP-41 on Stellar Testnet",
        f"{info['transactions']} successful applied transactions form {info['pairs']} pairs "
        f"across {info['methods']} methods and {info['rounds']} rounds. Each pair has the same "
        "signer, arguments, return XDR and ordered normalized events. Setup calls are excluded.",
        f"Ledgers {info['firstLedger']}–{info['lastLedger']} include {info['sameLedgerPairs']} "
        f"same-ledger pairs. The largest gap within a pair is {info['maxLedgerGap']} ledgers. "
        "Ledger state and network conditions can vary between transactions.",
        "Total change is 100 × (Rattle sum − Rust sum) / Rust sum. "
        "Mean method change gives each method with a positive Rust sum equal weight. "
        "Zero baselines count in totals and paired comparisons. Undefined percentages appear "
        "as n/a, empty CSV cells or JSON null. Each paired difference is Rattle minus Rust. "
        "W/T/L counts pairs with lower, equal or higher Rattle values.",
        "## Applied measurements",
        "All fees are in stroops. feeCharged includes inclusionFee and resourceFee. "
        "The charged resource fee includes non-refundable charges and net refundable charges, "
        "including rent. Component rows overlap. Core meters CPU instructions (cpu_insn) "
        "and memory bytes (mem_byte) during execution. Memory totals add the per-call "
        "measurements and do not estimate peak process memory.",
    ]
    timing = sorted(k for k in totals if "_nsecs" in k)
    other = sorted(set(totals).difference(APPLIED, FEES, BUDGETS, timing))
    for title, keys, note in [
        ("", APPLIED + FEES, ""),
        ("Requested budgets", BUDGETS, "These are the declared instruction and fee limits."),
        ("Other reported counters", other, ""),
        ("Node timing", timing, "Node-local timings in nanoseconds are noisy. They do not determine billing."),
    ]:
        rows = []
        for key in keys:
            if key not in totals:
                continue
            data = totals[key]
            rows.append([
                key, data["rustTotal"], data["rattleTotal"], pct(data["changePct"]),
                pct(data["meanMethodChangePct"]), data["positiveRustMethods"],
                " / ".join(str(number(data[x])) for x in ("deltaMin", "deltaMedian", "deltaMax")),
                "/".join(str(data[x]) for x in ("lower", "equal", "higher")),
            ])
        if rows:
            if title:
                parts.append("## " + title)
            if note:
                parts.append(note)
            parts.append(table(["Metric", "Rust sum", "Rattle sum", "Total change",
                                "Mean method change", "Positive methods", "Paired Δ min / median / max",
                                "W/T/L"], rows))
    def cell(data):
        return f"{data['rustTotal']} → {data['rattleTotal']} ({pct(data['changePct'])})"

    parts.extend([
        "## Method totals",
        "Each cell shows Rust → Rattle and the percentage change across the ten rounds.",
        table(["Method", *APPLIED], [
            [method, *(cell(stats[key]) for key in APPLIED)]
            for method, stats in methods.items()
        ]),
        "[All method statistics](summary.csv) include paired differences and zero-baseline counts "
        "for every metric. [Overview](overview.json) contains the combined results.",
    ])
    return "\n\n".join(parts) + "\n"


def summarize(path):
    info, methods = compare(*load(path))
    markdown = report(info, methods)
    totals = info["metrics"]
    with path.with_name("summary.csv").open("w", newline="", encoding="utf-8") as f:
        writer = csv.DictWriter(f, fieldnames=["method", "metric", *totals["feeCharged"]])
        writer.writeheader()
        for method, metrics in [("all", totals), *methods.items()]:
            for key, data in metrics.items():
                writer.writerow(dict(method=method, metric=key, **{k: number(v) for k, v in data.items()}))
    path.with_name("overview.json").write_text(
        json.dumps(info, default=number, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    path.with_name("report.md").write_text(markdown, encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rows", type=Path, help="rows.jsonl, with reports written alongside it")
    try:
        summarize(parser.parse_args().rows)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
