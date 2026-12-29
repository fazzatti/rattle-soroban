"""Make comparison.html from a verified SEP-41 capture and its offline summaries."""

import argparse
import csv
import hashlib
import json
import re
from pathlib import Path

from analysis import METHODS, ROUNDS, SIDES, compare, load, number, require, unique, validate, validate_metrics


def read(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique)


def contracts(directory):
    # Do not embed the settings object. The runner may have private options.
    settings = read(directory / "settings.json")
    require(isinstance(settings, dict), "invalid settings.json")
    sizes = settings.get("sizes", {})
    require(isinstance(sizes, dict), "invalid settings.json sizes")
    result = []
    for side in SIDES:
        address = settings.get(side)
        require(isinstance(address, str) and re.fullmatch(r"C[A-Z2-7]{55}", address),
                f"invalid {side} contract address")
        size = sizes.get(side)
        require(size is None or type(size) is int and size > 0, f"invalid {side} Wasm size")
        item = dict(address=address, size=size)
        wasm = directory / f"{side}.wasm"
        if wasm.is_file():
            from artifacts import parts
            code = wasm.read_bytes()
            require(size == len(code) and hashlib.sha256(code).hexdigest() == settings.get("hashes", {}).get(side),
                    f"unexpected {side} Wasm")
            item["initialPages"] = parts(code)[2]
        result.append(item)
    require(result[0]["address"] != result[1]["address"], "expected distinct contract addresses")
    return result


def checked_summary(directory, totals, methods):
    # Reject stale reports, including a summary for a different choice of rounds.
    combined = {"all": totals, **methods}
    columns = list(totals["resourceFee"])
    parsed = {}
    with (directory / "summary.csv").open(encoding="utf-8", newline="") as f:
        reader = csv.DictReader(f)
        require(reader.fieldnames == ["method", "metric", *columns], "unexpected summary.csv columns")
        for row in reader:
            method, key = row["method"], row["metric"]
            require(None not in row and method in combined and key in totals and (method, key) not in parsed,
                    f"summary.csv:{reader.line_num} unknown or repeated measurement")
            expected = combined[method][key]
            for col in columns:
                value = number(expected.get(col))
                require(row[col] == ("" if value is None else str(value)),
                        f"summary.csv:{reader.line_num} {method} {key} differs in {col}")
            # Integer strings preserve the full precision of XDR counts in JavaScript.
            parsed[method, key] = dict(rust=row["rustTotal"], rattle=row["rattleTotal"],
                                       change=number(expected["changePct"]))
    require(len(parsed) == len(combined) * len(totals), "incomplete summary.csv")
    return parsed


# Explicit admission list. No inclusion charge, bid, transaction total, rent
# component or estimated resource fee may enter a chart, ranking or download.
# Contract execution counters are optional independent views.
FEE = "resourceFeeExRent"
COLUMNS = (FEE, "cpu_insn", "mem_byte", "read_entry", "write_entry", "ledger_read_byte",
           "ledger_write_byte", "read_key_byte", "write_key_byte", "read_code_byte", "write_code_byte",
           "read_data_byte", "write_data_byte", "emit_event", "emit_event_byte", "max_rw_key_byte",
           "max_rw_data_byte", "max_rw_code_byte", "max_emit_event_byte", "footprintReadOnly",
           "footprintReadWrite", "transactionBytes")


def rows(directory, name):
    return [json.loads(line, object_pairs_hook=unique)
            for line in (directory / f"{name}.jsonl").read_text(encoding="utf-8").splitlines()]


def fee_excluding_rent(values):
    # Applied XDR records rent inside the refundable component, after refunds.
    # Keep raw audit inputs intact and subtract it exactly once per receipt.
    require({"resourceFee", "nonRefundableFee", "refundableFee", "rentFee"} <= values.keys(),
            "missing applied resource fee breakdown")
    require(0 <= values["rentFee"] <= values["refundableFee"], "invalid rent component")
    return values["resourceFee"] - values["rentFee"]


def pack(groups, fields, setup, settings, checks=None):
    keys = [FEE, *(k for k in COLUMNS[1:] if k in fields)]

    def project(row):
        values = row["metrics"]
        metrics = {k: values[k] for k in keys[1:]}
        metrics[FEE] = fee_excluding_rent(values)
        return dict(hash=row["hash"], ledger=row["ledger"], metrics=metrics)

    # Everything downstream, including sorting, shares and pair counts, uses
    # the same projected observations as the drilldowns and download.
    groups = {m: [tuple(map(project, pair)) for pair in pairs] for m, pairs in groups.items()}
    info, methods = compare(groups, keys)

    def totals(stats):
        return dict(rust=str(stats["rustTotal"]), rattle=str(stats["rattleTotal"]),
                    change=number(stats["changePct"]))

    metrics = []
    for key in keys:
        stats = info["metrics"][key]
        metrics.append(dict(
            key=key, total=totals(stats), methods=[totals(methods[m][key]) for m in METHODS],
            counts=[stats[k] for k in ("lower", "equal", "higher")],
            zeros=[stats[k] for k in ("zeroToZero", "zeroToPositive")],
        ))

    def receipt(row):
        return dict(hash=row["hash"], ledger=row["ledger"],
                    values=[str(row["metrics"][key]) for key in keys])

    return dict(
        contracts=settings, metrics=metrics, names=METHODS,
        setup=[[receipt(project(row)) for row in pair] for pair in setup],
        rounds=[[[receipt(row) for row in pair] for pair in groups[m]] for m in METHODS],
        checks=[[receipt(project(row)) for row in pair] for pair in (checks or [])],
        first=info["firstLedger"], last=info["lastLedger"], same=info["sameLedgerPairs"],
        gap=info["maxLedgerGap"], pairs=info["pairs"], transactions=info["transactions"],
    )


def check_receipt(row, seen):
    validate_metrics(row["metrics"])
    require(re.fullmatch(r"[0-9a-f]{64}", row["hash"]) and row["hash"] not in seen and
            type(row["ledger"]) is int and row["ledger"] > 0, "invalid or repeated receipt")
    seen.add(row["hash"])


def setup_pairs(entries, sides, seen):
    setup = {}
    for row in entries:
        check_receipt(row, seen)
        key = row["side"], row["method"]
        require(key not in setup and row["round"] == 0, "invalid setup receipt")
        setup[key] = row
    require(set(setup) == {(s, k) for s in sides for k in ("upload", "deploy")}, "wrong setup set")
    return setup


def dashboard_data(directory):
    # A historical two-contract capture still gets its original independent
    # summary checks. Project to COLUMNS before recomputing display statistics.
    groups, fields = load(directory / "rows.jsonl")
    info, methods = compare(groups, fields)
    require(read(directory / "overview.json") == json.loads(json.dumps(info, default=number)),
            "overview.json does not agree with rows.jsonl")
    checked_summary(directory, info["metrics"], methods)
    seen = {row["hash"] for pairs in groups.values() for pair in pairs for row in pair}
    setup = setup_pairs(rows(directory, "setup"), SIDES, seen)
    ordered = [[setup[s, k] for s in SIDES] for k in ("upload", "deploy")]
    return pack(groups, fields, ordered, contracts(directory))


def matched(rows_by_phase, methods, seen, settings):
    index = {}
    for row in rows_by_phase:
        check_receipt(row, seen)
        side = row["side"]
        require(side in SIDES and row["contract"] == settings[side], "contract mismatch")
        validate(row)
        key = row["method"], row["round"], side
        require(key not in index, "repeated observation")
        index[key] = row
    expect = {(m, n, s) for m in methods for n in ROUNDS for s in SIDES}
    require(set(index) == expect, "incomplete matched observations")
    for method in methods:
        for n in ROUNDS:
            pair = [index[method, n, s] for s in SIDES]
            for field in ("signer", "args", "result", "events"):
                require(all(row[field] == pair[0][field] for row in pair), "different " + field)
    return index


def paired_data(directory, rounds=ROUNDS):
    settings = read(directory / "settings.json")
    require(settings["rust"] != settings["rattle"], "expected two different contracts")
    seen = set()
    setup = setup_pairs(rows(directory, "setup"), SIDES, seen)
    calls = matched(rows(directory, "workload"), METHODS, seen, settings)
    fresh = matched(rows(directory, "readback"), ["allowance"], seen, settings)
    require(len({r["result"] for r in fresh.values()}) == 1, "inconsistent allowance readback")
    require(max(r["ledger"] for r in calls.values()) <= min(r["ledger"] for r in fresh.values()),
            "readbacks must follow the complete workload")
    fields = set(next(iter(calls.values()))["metrics"])
    for row in (*setup.values(), *calls.values(), *fresh.values()):
        require(fields == set(row["metrics"]), "different metric sets")

    def pairs(index, method, numbers):
        return [tuple(index[method, n, side] for side in SIDES) for n in numbers]

    groups = {m: pairs(calls, m, rounds) for m in METHODS}
    ordered = [[setup[s, k] for s in SIDES] for k in ("upload", "deploy")]
    return pack(groups, fields, ordered, contracts(directory), pairs(fresh, "allowance", ROUNDS))


def generate(directory):
    with_checks = (directory / "workload.jsonl").is_file()
    if with_checks:
        captures = [paired_data(directory, rounds) for rounds in (ROUNDS, ROUNDS[1:], ROUNDS[:1])]
    else:
        captures = [dashboard_data(directory)]
    data = json.dumps(captures, separators=(",", ":"), allow_nan=False)
    page = PAGE.replace("__CAPTURE__", data.replace("<", "\\u003c"))
    (directory / "comparison.html").write_text(page, encoding="utf-8")
    # Each transaction appears once regardless of the selected period.
    phases = ("setup", "workload", "readback") if with_checks else ("setup", "rows")
    counters = [m["key"] for m in captures[0]["metrics"] if m["key"] != FEE]
    columns = ["phase", "method", "round", "implementation", "ledger", "resourceFeeExRentStroops",
               "transactionHash", "explorer"]
    with (directory / "resource-fees.csv").open("w", encoding="utf-8", newline="") as f, \
            (directory / "measurements.csv").open("w", encoding="utf-8", newline="") as g:
        fees, measurements = csv.writer(f), csv.writer(g)
        fees.writerow(columns)
        measurements.writerow(columns + counters)
        for phase in phases:
            for row in rows(directory, phase):
                base = [phase, row["method"], row["round"], row["side"].title(), row["ledger"],
                        fee_excluding_rent(row["metrics"]), row["hash"],
                        "https://stellar.expert/explorer/testnet/tx/" + row["hash"]]
                fees.writerow(base)
                measurements.writerow(base + [row["metrics"][k] for k in counters])


PAGE = r"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>SEP-41 token comparison · Soroban resources on Testnet</title>
<style>
:root {
  color-scheme:light;
  --paper:#f8f8f3; --ink:#162c2a; --muted:#53655f; --rule:#ced7d1;
  --teal:#006750; --mint:#e2f2e9; --rust:#425c8b; --up:#a23f20; --soft:#edf0eb;
  --serif:"Iowan Old Style",Baskerville,"Palatino Linotype",Georgia,serif;
  --mono:"SFMono-Regular",Consolas,"Liberation Mono",monospace;
}
* {box-sizing:border-box}
body {
  margin:0; background:var(--paper); color:var(--ink);
  font:15px/1.45 "Avenir Next",Avenir,"Segoe UI",sans-serif;
  font-variant-numeric:tabular-nums; -webkit-font-smoothing:antialiased;
}
main {max-width:1450px; margin:auto; padding:0 clamp(16px,4vw,68px) 28px}
h1,h2,p {margin:0}
h1 {font:normal clamp(2.1rem,4.3vw,4.1rem)/1.06 var(--serif); letter-spacing:-.046em}
h2 {font:normal 1.6rem/1.18 var(--serif); letter-spacing:-.025em}
small {font:500 .8rem "Avenir Next",Avenir,"Segoe UI",sans-serif; letter-spacing:0; color:var(--muted)}
a {color:var(--teal); text-decoration:underline; text-decoration-thickness:1px; text-underline-offset:3px}
a:hover {text-decoration-thickness:2px}
button,select,summary {color:inherit; font:inherit; cursor:pointer}
button {padding:0; border:0; background:none}
:focus-visible {outline:3px solid #215db1; outline-offset:2px}
.mast,.mast strong,.lede,.title-row,.select,footer {display:flex; align-items:center; gap:12px}
.mast,.lede,.title-row,footer {justify-content:space-between}
.mast {padding:16px 0; border-bottom:1px solid var(--rule); font-size:13px}
.mast strong {letter-spacing:.015em; gap:9px}
.mast strong span {color:#80958b; font-weight:400}
.network,.focus span,footer {
  text-transform:uppercase; letter-spacing:.095em; font:600 .7rem/1.4 var(--mono);
}
.network {color:var(--teal)}
.lede {padding:clamp(24px,3.5vw,46px) 0 32px; flex-wrap:wrap}
#scope {margin-top:10px; color:var(--muted)}
#build {margin-top:6px; font-size:13px; color:var(--muted); max-width:650px}
#build code {font:12px var(--mono); color:var(--rust)}
#contracts {display:grid; gap:7px; font-size:13px}
#contracts>div {display:grid; grid-template-columns:96px auto auto; align-items:center; gap:15px}
#contracts strong::before {content:""; display:inline-block; margin-right:7px; width:9px; height:9px; background:currentColor}
#contracts a {color:var(--ink); font:13px var(--mono)}
#contracts small {text-align:right}
.rust,#rounds td:nth-child(2) a {color:var(--rust)}
.rattle,.lower {color:var(--teal)}
.higher {color:var(--up)}
.equal {color:var(--muted)}
.title-row {min-height:40px; flex-wrap:wrap; gap:8px}
.title-row small {margin-left:.7em}
.filters {display:flex; flex-wrap:wrap; gap:8px 20px; min-width:0}
[hidden] {display:none !important}
.select {font-size:13px; color:var(--muted); gap:8px; max-width:100%}
select {
  min-width:0; max-width:100%; border:1px solid #a5b4ad; border-radius:5px; background:white;
  color:var(--ink); padding:7px 9px; font-size:14px; font-weight:550;
}
#metric {max-width:min(65vw,25rem)}
#primary {
  display:grid; grid-template-columns:repeat(var(--panels,3),minmax(0,1fr)); gap:1px;
  margin-top:12px; border:1px solid var(--rule); background:var(--rule);
}
#primary button {
  text-align:left; padding:14px clamp(12px,1.7vw,26px); background:white;
  transition:background-color .15s; overflow-wrap:anywhere;
}
#primary button:hover {background:var(--soft)}
#primary button[aria-pressed=true] {box-shadow:inset 0 -4px var(--teal); background:var(--mint)}
#primary button>span {font-size:14px; font-weight:600}
#primary button>strong {display:block; font:600 clamp(1.6rem,2.45vw,2.4rem)/1.28 var(--serif); letter-spacing:-.025em}
#primary button>small {display:block; margin-top:4px; font-family:var(--mono); font-size:12px}
.focus {
  display:grid; grid-template-columns:1.5fr 1fr 1fr; gap:20px;
  padding:22px 0 14px; border-bottom:1px solid var(--rule);
}
.focus>div+div {border-left:1px solid var(--rule); padding-left:clamp(16px,3vw,46px)}
.focus span,footer {color:var(--muted)}
.focus strong {display:block; margin-top:4px; font-size:1.42rem; font-weight:550; letter-spacing:-.02em}
.measure strong {overflow-wrap:anywhere}
.focus p,.caption,#note,.notes {font-size:13px; color:var(--muted)}
#note {margin:10px 0 24px}
#period-note {padding:12px 16px; margin:-10px 0 25px; background:var(--soft); border-left:3px solid var(--rust); font-size:14px}
#split {display:flex; width:min(100%,255px); height:7px; margin-top:6px}
#split i {background:var(--teal)}
#split i+i {background:#a5b4ad}
#split i:last-child {background:var(--up)}
.workspace {
  display:grid; grid-template-columns:minmax(0,1.48fr) minmax(0,1fr);
  gap:clamp(24px,3vw,50px); margin-bottom:24px;
}
.workspace section {min-width:0; border-top:2px solid var(--ink); padding-top:12px}
.caption {padding:8px 0 11px}
.scroll {overflow-x:auto; scrollbar-width:thin; border-bottom:1px solid var(--rule)}
table {width:100%; border-collapse:collapse; font:13px/1.35 var(--mono); white-space:nowrap}
th,td {text-align:right; padding:0 7px; height:39px}
th:first-child,td:first-child {text-align:left}
thead th {background:var(--soft); font:600 12px "Avenir Next",Avenir,"Segoe UI",sans-serif}
tbody th {font-weight:500}
tbody tr {border-top:1px solid #dce3df}
tbody tr:hover {background:#edf3ef}
tbody tr.active {background:var(--mint); box-shadow:inset 3px 0 var(--teal)}
#methods tbody tr {cursor:pointer}
#methods button {min-height:34px; padding:0 5px; text-align:left}
#methods button[aria-pressed=true] {font-weight:bold; color:var(--teal)}
#methods button:hover {text-decoration:underline; text-underline-offset:3px}
.axis {width:24%; min-width:65px; text-align:center}
.track {display:block; position:relative; height:13px}
.track::before {position:absolute; content:""; height:25px; left:50%; top:-6px; border-left:1px solid #85968f}
.track i {position:absolute; top:2px; height:9px; background:currentColor}
.track i.lower {right:50%}
.track i.higher {left:50%}
#rounds td a,#installation td a {display:inline-block; padding:9px 0; font-weight:600; text-decoration-color:#a9c9bf}
#rounds td:last-child {color:var(--muted)}
#check {border-top:2px solid var(--ink); padding:16px 0 24px}
#check details {border:1px solid var(--rule); background:white; padding:12px 16px}
#check summary {color:var(--teal)}
#checks td a {display:inline-block; padding:8px 0}
#lifecycle {border-top:2px solid var(--ink); padding:16px 0 21px}
#installation tr:last-child {background:var(--mint); font-weight:600}
#lifecycle .notes {font-size:14px; color:var(--ink); line-height:1.55}
#lifecycle .notes strong {color:var(--teal)}
#lifecycle .notes p {min-width:0}
details {border-block:1px solid var(--rule); padding:14px 0}
summary {font-weight:600}
.notes {display:grid; grid-template-columns:1fr 1fr; gap:12px 36px; padding:16px 0 5px}
footer {padding-top:18px; font-size:10px}
@media(max-width:1120px) {
  .workspace {grid-template-columns:1fr}
  #primary button>small {font-size:11px}
  .axis {width:32%}
}
@media(max-width:840px) {
  #primary {grid-template-columns:repeat(var(--panels,3),minmax(0,1fr))}
  .lede {align-items:flex-start; gap:18px}
  .focus {grid-template-columns:1fr 1fr; gap:15px}
  .focus .measure {grid-column:1/-1}
  .focus>div:nth-child(2) {padding:0; border:0}
  .title-row small {display:block; margin:3px 0}
  .notes {grid-template-columns:1fr}
}
@media(max-width:620px) {
  .mast {font-size:11px}
  .mast strong {gap:5px}
  .network,.focus span {font-size:10px; letter-spacing:.035em}
  .mast svg {width:26px}
  #contracts {width:100%}
  #contracts>div {gap:5px; grid-template-columns:86px 1fr auto}
  #contracts a,#contracts small {font-size:11px}
  #primary button>span {font-size:13px}
  #primary {grid-template-columns:1fr}
  #primary button {display:grid; grid-template-columns:1fr auto; padding:10px 13px}
  #primary button>small {font-family:inherit; font-size:11px; grid-column:1}
  #primary button>strong {grid-column:2; grid-row:1/3; align-self:center; font-size:1.45rem}
  #primary button[aria-pressed=true] {box-shadow:inset 3px 0 var(--teal)}
  h2 {font-size:1.4rem}
  .focus strong {font-size:1.17rem}
  .focus p {font-size:12px}
  table {font-size:12px}
  th,td {padding-inline:5px; height:43px}
  .axis {display:none}
  .scroll th:first-child {position:sticky; left:0; z-index:1; background:var(--soft)}
  .scroll tbody tr.active th {background:var(--mint)}
  footer {align-items:flex-start; flex-direction:column}
}
@media print {
  body {background:white}
  main {padding:0}
  .workspace {display:block}
  .workspace section {break-inside:avoid; margin-top:12px}
  .scroll {overflow:visible}
  th,td {height:23px}
  .select {display:none}
  #primary {grid-template-columns:repeat(var(--panels,3),minmax(0,1fr))}
  #primary button {padding:6px}
}
</style>
</head>
<body>
<main>
  <header>
    <div class="mast">
      <strong><svg viewBox="0 0 36 22" width="36" height="22" aria-hidden="true">
        <path d="M0 3h18l-5 7H0zM0 13h11l-5 7H0z" fill="#496290"/>
        <path d="M17 13h19v7H12zM24 3h12v7H19z" fill="#006954"/>
      </svg>Rattle <span> / </span> Contract research</strong>
      <span class="network">Stellar Testnet</span>
    </div>
    <div class="lede">
      <div>
        <h1>SEP-41 token comparison</h1>
        <p id="scope"></p>
        <p id="build" hidden>Rust uses OpenZeppelin with <code>stellar contract build --optimize=true</code>. Rattle uses the verified deployment.</p>
      </div>
      <div id="contracts" aria-label="Deployed token contracts"></div>
    </div>
  </header>
  <noscript>This offline dashboard needs JavaScript. The resource-fees.csv file contains the underlying values.</noscript>
  <section aria-labelledby="summary-title">
    <div class="title-row">
      <h2 id="summary-title"><span id="heading">Resource fees excluding rent</span> <small id="measure-hint"></small></h2>
      <div class="filters">
        <label class="select" id="period-filter" hidden>Rounds <select id="period"></select></label>
        <label class="select">Measurement <select id="metric"></select></label>
      </div>
    </div>
    <div id="primary" role="group" aria-label="Workload totals from Rust to Rattle"></div>
    <div class="focus" aria-live="polite" aria-atomic="true">
      <div class="measure">
        <span id="unit"></span>
        <strong id="difference"></strong>
        <p id="levels"></p>
      </div>
      <div>
        <span>Largest share of Rust usage</span>
        <strong id="largest"></strong>
        <p id="baseline"></p>
      </div>
      <div>
        <span>Lower / equal / higher</span>
        <strong id="counts"></strong>
        <div id="split" aria-hidden="true"><i></i><i></i><i></i></div>
      </div>
    </div>
    <p id="note"></p>
    <p id="period-note" hidden></p>
  </section>
  <div class="workspace">
    <section aria-labelledby="methods-title">
      <div class="title-row">
        <h2 id="methods-title">Method totals</h2>
        <label class="select">Sort <select id="sort">
          <option value="impact">Largest difference</option>
          <option value="higher">Largest increase</option>
          <option value="lower">Largest decrease</option>
          <option value="name">Method name</option>
        </select></label>
      </div>
      <p class="caption" id="chart-caption"></p>
      <div class="scroll" tabindex="0" role="region" aria-label="Method totals">
        <table id="methods" aria-describedby="chart-caption">
          <thead><tr><th scope="col">Method</th><th scope="col" class="left"></th><th scope="col" class="right"></th>
            <th scope="col">Δ total</th><th scope="col" class="axis">← 0 →</th><th scope="col">Change</th></tr></thead>
          <tbody></tbody>
        </table>
      </div>
      <p class="caption">Choose a method to inspect the selected rounds. Bars share one scale for this metric.</p>
    </section>
    <section aria-labelledby="rounds-title" id="details">
      <div class="title-row">
        <h2 id="rounds-title">Round detail</h2>
        <select id="method" aria-label="Method for round detail"></select>
      </div>
      <p class="caption" id="round-caption" aria-live="polite"></p>
      <div class="scroll" tabindex="0" role="region" aria-label="Applied transaction pairs">
        <table id="rounds" aria-describedby="round-caption">
          <thead><tr><th scope="col">Round</th><th scope="col" class="left"></th>
            <th scope="col" class="right"></th><th scope="col">Δ</th><th scope="col">Ledger gap</th></tr></thead>
          <tbody></tbody>
        </table>
      </div>
      <p class="caption">Select either value to open its public transaction on Stellar Expert.</p>
    </section>
  </div>
  <section id="check" hidden aria-labelledby="check-title">
    <h2 id="check-title">Allowance after the last burn</h2>
    <p class="caption" id="check-caption"></p>
    <details>
      <summary id="check-summary"></summary>
      <div class="scroll" tabindex="0" role="region" aria-label="Separate allowance reads">
        <table id="checks" aria-describedby="check-caption">
          <thead><tr><th>Round</th><th class="left"></th><th class="right"></th>
            <th>Δ</th><th>Ledger gap</th></tr></thead><tbody></tbody>
        </table>
      </div>
    </details>
  </section>
  <section id="lifecycle" aria-labelledby="installation-title">
    <h2 id="installation-title">Deployment and calls</h2>
    <p class="caption" id="installation-caption"></p>
    <div class="scroll" tabindex="0" role="region" aria-label="Setup and total measurements">
      <table id="installation" aria-describedby="installation-caption">
        <thead><tr><th>Phase</th><th class="left"></th><th class="right"></th><th>Difference</th><th>Change</th></tr></thead>
        <tbody></tbody>
      </table>
    </div>
    <div class="notes">
      <p id="setup-note"></p>
      <p id="fee-note"></p>
    </div>
  </section>
  <details>
    <summary>Method, fee accounting and limits</summary>
    <div class="notes">
      <p>Each method has ten successful pairs across the full workload. The signer, arguments, return XDR and ordered
        normalized events match within each pair. Each observation is an applied Testnet transaction.
        The primary totals exclude upload and deployment. Each contract has its own code upload.</p>
      <p>Change is the difference between the two totals divided by the Rust total.
        A method using twice as much Rust CPU has twice the influence on CPU savings.
        Memory and fees use their own totals. Zero values still count.</p>
      <p>For each transaction we add the non-refundable and net refundable resource charges, then
        subtract the storage rent recorded by Testnet. This keeps charges for instructions, ledger access,
        transaction size and events. All fee totals and differences exclude rent, inclusion fees and bids.</p>
      <p id="ledger-note"></p>
    </div>
  </details>
  <footer><span>SEP-41 · Applied calls</span><span>Self-contained report · Explorer links open online</span></footer>
</main>
<script type="application/json" id="data">__CAPTURE__</script>
<script>
"use strict";
const get = id => document.getElementById(id);
const captures = JSON.parse(get("data").textContent);
let period = 0, data = captures[0];
const sideNames = ["Rust", "Rattle"];
const periods = ["All 10 rounds", "Repeat calls · 2–10", "First round only"];
get("build").hidden = captures.length === 1;
get("period-filter").hidden = captures.length === 1;
captures.forEach((_,i) => get("period").append(new Option(periods[i], String(i))));
const fmt = new Intl.NumberFormat("en-US");
const num = n => fmt.format(BigInt(n));
const abs = n => n < 0n ? -n : n;
const signed = n => (n > 0n ? "+" : n < 0n ? "−" : "") + num(abs(n));
const tone = n => n < 0n ? "lower" : n > 0n ? "higher" : "equal";
const delta = m => BigInt(m.rattle) - BigInt(m.rust);
const percent = n => {
  if (n === null) return "n/a";
  const amount = Math.abs(n);
  const digits = amount && amount < 0.01 ? amount.toPrecision(2) : amount.toFixed(2);
  return (n > 0 ? "+" : n < 0 ? "−" : "") + digits + "%";
};
function element(tag, text, cls) {
  const e = document.createElement(tag);
  if (text !== undefined) e.textContent = text;
  if (cls) e.className = cls;
  return e;
}
function explorer(kind, id, label, text) {
  const a = element("a", text);
  a.href = "https://stellar.expert/explorer/testnet/" + kind + "/" + id;
  a.target = "_blank";
  a.rel = "noopener noreferrer";
  a.title = label + " · " + id;
  a.setAttribute("aria-label", label + " on Stellar Expert (opens a new tab)");
  return a;
}
const labels = new Map([
  ["resourceFeeExRent", "Resource fees excluding rent"], ["cpu_insn", "CPU instructions"], ["mem_byte", "Metered memory"],
  ["footprintReadOnly", "Read-only keys"], ["footprintReadWrite", "Read-write keys"],
  ["transactionBytes", "Transaction bytes"], ["emit_event_byte", "Event and return bytes"],
  ["ledger_read_byte", "Disk read bytes"], ["ledger_write_byte", "Ledger write bytes"],
  ["read_entry", "Entries read"], ["write_entry", "Entries written"], ["emit_event", "Events"]
]);
function describe(key) {
  const label = labels.get(key) || key.replaceAll("_", " ");
  const unit = key === "resourceFeeExRent" ? "stroops" : /byte/i.test(key) ? "bytes" :
    key === "cpu_insn" ? "instructions" : key.includes("entry") ? "entries" :
    key.includes("event") ? "events" : key.startsWith("footprint") ? "keys" : "count";
  let note = "Totals add all individual observations for each implementation.";
  if (key === "transactionBytes") note = "Byte length of the applied signed transaction envelope in XDR.";
  if (key.startsWith("footprint")) note = "Number of keys in the footprint on each applied transaction.";
  if (key.startsWith("max_")) note = "The total adds per-call maxima. Round detail shows each individual maximum.";
  if (key === "ledger_read_byte") note = "A zero disk read can coexist with reads of live in-memory ledger entries.";
  if (key === "resourceFeeExRent") note = "Every fee shown excludes storage rent, inclusion fees and bids. The explorer shows the full transaction.";
  if (key === "cpu_insn") note = "Stellar Core metered these instructions during execution.";
  if (key === "mem_byte") {
    note = "These totals add metered bytes across calls. They do not measure peak process memory.";
    if (data.contracts[0].initialPages === 1 && data.contracts[1].initialPages === 0)
      note += " Rust starts with one 64 KiB Wasm page. Rattle starts with zero and allocates a page when needed.";
  }
  return {label, unit, note};
}
const primary = get("primary");
const categories = new Map();
const highlights = data.metrics.flatMap((m, i) =>
  ["resourceFeeExRent", "cpu_insn", "mem_byte"].includes(m.key) ? [i] : []);
primary.style.setProperty("--panels", highlights.length);
data.metrics.forEach((m,i) => {
  const {label} = describe(m.key);
  const groupName = i === 0 ? "Fees" : "Execution and ledger measurements";
  if (!categories.has(groupName)) {
    const group = element("optgroup");
    group.label = groupName;
    categories.set(groupName, group);
    get("metric").append(group);
  }
  categories.get(groupName).append(new Option(label, String(i)));
});
data.names.forEach((name, i) => get("method").append(new Option(name, String(i))));
let metric = 0, method = data.names.indexOf("allowance");
highlights.forEach(i => {
  const b = element("button");
  b.type = "button";
  b.append(element("span", describe(data.metrics[i].key).label), element("strong"), element("small"));
  b.addEventListener("click", () => chooseMetric(i));
  primary.append(b);
});
function chooseMetric(index) {
  metric = index;
  data = captures[period];
  const [left, right] = sideNames;
  get("metric").value = String(index);
  const m = data.metrics[metric], d = delta(m.total);
  const {label, unit, note} = describe(m.key);
  get("heading").textContent = label;
  get("measure-hint").textContent = "Rust → Rattle · " + periods[period];
  Array.from(primary.children).forEach((b,j) => {
    const i = highlights[j];
    const {key, total} = data.metrics[i];
    const detail = describe(key);
    b.setAttribute("aria-pressed", String(i === metric));
    b.children[1].textContent = percent(total.change);
    b.children[1].className = tone(delta(total));
    b.children[2].textContent = num(total.rust) + " → " + num(total.rattle);
    b.setAttribute("aria-label", detail.label + ", " + periods[period] + ", Rust " + num(total.rust) +
      " to Rattle " + num(total.rattle) + " " + detail.unit + ", change " + percent(total.change));
  });
  get("contracts").replaceChildren();
  for (const [i,c] of data.contracts.entries()) {
    const title = sideNames[i];
    const row = element("div");
    row.append(element("strong", title, title.toLowerCase()),
      explorer("contract", c.address, title + " contract", c.address.slice(0,8) + "…" + c.address.slice(-6) + " ↗"),
      element("small", c.size ? num(c.size) + " B Wasm" : ""));
    get("contracts").append(row);
  }
  get("scope").textContent = data.names.length + " methods × 10 rounds per token · Rust and Rattle";
  get("ledger-note").textContent = left + " → " + right + " · Ledgers " + num(data.first) + "–" + num(data.last) +
    ". " + data.same + " of " + data.pairs + " pairs shared a ledger. The largest gap was " + data.gap +
    (data.gap === 1 ? " ledger. " : " ledgers. ") +
    (captures.length > 1 ? "The Rattle workload ran later. Both tokens used the same approval expiry. " : "") +
    "Network conditions can vary between calls.";
  document.querySelectorAll(".left").forEach(e => e.textContent = left);
  document.querySelectorAll(".right").forEach(e => e.textContent = right);
  get("unit").textContent = right + " − " + left + " · " + data.pairs + " calls each";
  get("difference").textContent = signed(d) + " " + unit + " (" + percent(m.total.change) + ")";
  get("difference").className = tone(d);
  get("levels").textContent = left + " " + num(m.total.rust) + " → " + right + " " + num(m.total.rattle);
  const total = BigInt(m.total.rust);
  const top = m.methods.reduce((best, row, i) => BigInt(row.rust) > BigInt(m.methods[best].rust) ? i : best, 0);
  const largest = m.methods[top];
  get("largest").textContent = total ? data.names[top] : "n/a";
  if (total) {
    const share = Number((BigInt(largest.rust) * 10000n + total / 2n) / total) / 100;
    get("baseline").textContent = share.toFixed(2) + "% of Rust · " + percent(largest.change) + " with Rattle";
  } else {
    get("baseline").textContent = "Rust reported zero for every method";
  }
  get("counts").textContent = m.counts.join(" / ");
  Array.from(get("split").children).forEach((part,i) => {
    part.style.width = (100 * m.counts[i] / data.pairs) + "%";
  });
  get("note").textContent = note + (m.zeros[0] + m.zeros[1] ?
    " Among pairs starting at zero, " + m.zeros[0] + " tied at zero and " + m.zeros[1] + " rose." : "");
  get("chart-caption").textContent = label + " in " + unit +
    " · " + (period === 2 ? "1 call" : data.rounds[0].length + " calls") + " per method";
  get("period-note").hidden = captures.length === 1;
  get("period-note").textContent = [
    "100 calls per token. The first round creates the allowance and recipient balance. The next nine update existing entries.",
    "90 calls per token. Rounds 2–10 reuse the allowance and recipient balance created in the first round.",
    "10 calls per token. Both contracts create the same entries and renew balances to 518,400 ledgers ahead."
  ][period];
  renderMethods();
  renderInstallation();
  renderChecks();
}
function renderInstallation() {
  const m = data.metrics[metric], {label, unit} = describe(m.key);
  get("installation-caption").textContent = label + " in " + unit + " · The first two rows link to the four setup transactions.";
  const body = get("installation").tBodies[0];
  body.replaceChildren();
  const totals = [BigInt(m.total.rust), BigInt(m.total.rattle)];
  function row(name, pair, refs) {
    const tr = body.insertRow();
    const th = element("th", name);
    th.scope = "row";
    tr.append(th);
    pair.forEach((v,i) => {
      const cell = tr.insertCell();
      if (refs) cell.append(explorer("tx", refs[i].hash, sideNames[i] + " " + name, num(v)));
      else cell.textContent = num(v);
    });
    const d = pair[1]-pair[0];
    tr.append(element("td", signed(d), tone(d)),
              element("td", percent(pair[0] ? 100*Number(d)/Number(pair[0]) : null), tone(d)));
  }
  const full = totals.slice();
  data.setup.forEach((refs,i) => {
    const pair = refs.map(r => BigInt(r.values[metric]));
    row(i === 0 ? "Code upload" : "Deployment + constructor", pair, refs);
    for (const j of [0,1]) full[j] += pair[j];
  });
  row(data.pairs + " calls", totals);
  if (period === 0) row("Upload, deployment and calls", full);
  get("setup-note").textContent = "Upload and deployment are one-time operations. Reusing an uploaded module avoids another upload.";
  get("fee-note").textContent = "This table uses the selected measure. Call totals always exclude setup and separate allowance checks.";
}
function renderChecks() {
  get("check").hidden = !data.checks.length;
  if (!data.checks.length) return;
  const {label, unit} = describe(data.metrics[metric].key);
  const totals = [0n,0n];
  data.checks.forEach(pair => pair.forEach((r,i) => totals[i] += BigInt(r.values[metric])));
  const d = totals[1] - totals[0];
  const pct = totals[0] ? 100 * Number(d) / Number(totals[0]) : null;
  const average = value => fmt.format(Number(value)/data.checks.length);
  get("check-caption").textContent = "Ten additional reads each for Rust and Rattle. " +
    "Each returned 43,999,990 base units. These reads are excluded from the workload and deployment totals.";
  get("check-summary").textContent = label + " per read · " + sideNames[0] + " " + average(totals[0]) +
    " → " + sideNames[1] + " " + average(totals[1]) + " " + unit + " (" + percent(pct) + ") · View rounds";
  renderRounds("checks", data.checks, "allowance check", unit);
}
function renderMethods() {
  const entries = data.metrics[metric].methods.map((v,i) => ({...v, i, d:delta(v)}));
  const mode = get("sort").value;
  const rank = d => mode === "lower" ? -d : mode === "higher" ? d : abs(d);
  entries.sort((a,b) => {
    const x = rank(a.d), y = rank(b.d);
    if (mode === "name" || x === y) return data.names[a.i].localeCompare(data.names[b.i], "en");
    return x > y ? -1 : 1;
  });
  const largest = entries.reduce((top,e) => abs(e.d) > top ? abs(e.d) : top, 0n);
  const body = get("methods").tBodies[0];
  body.replaceChildren();
  for (const e of entries) {
    const tr = body.insertRow();
    tr.dataset.index = String(e.i);
    const th = element("th"), b = element("button", data.names[e.i]);
    th.scope = "row";
    b.type = "button";
    b.setAttribute("aria-controls", "details");
    th.append(b);
    const plot = element("td", undefined, "axis"), track = element("span", undefined, "track");
    plot.setAttribute("aria-hidden","true");
    if (e.d) {
      const bar = element("i", undefined, tone(e.d));
      bar.style.width = Math.max(0.6, Number(5000n * abs(e.d) / largest) / 100) + "%";
      track.append(bar);
    }
    plot.append(track);
    tr.append(th, element("td", num(e.rust)), element("td", num(e.rattle)),
      element("td", signed(e.d), tone(e.d)), plot, element("td", percent(e.change), tone(e.d)));
    tr.addEventListener("click", () => {
      chooseMethod(e.i);
      if (matchMedia("(max-width:1120px)").matches) get("details").scrollIntoView({block:"nearest"});
    });
  }
  chooseMethod(method ?? entries[0].i);
}
function chooseMethod(index) {
  method = index;
  get("method").value = String(index);
  for (const tr of get("methods").tBodies[0].rows) {
    const active = Number(tr.dataset.index) === method;
    tr.classList.toggle("active", active);
    tr.querySelector("button").setAttribute("aria-pressed", String(active));
  }
  const {label, unit} = describe(data.metrics[metric].key);
  get("round-caption").textContent = data.names[method] + " · " + label + " in " + unit;
  renderRounds("rounds", data.rounds[method], data.names[method], unit, period === 1 ? 2 : 1);
}
function renderRounds(table, pairs, name, unit, start = 1) {
  const body = get(table).tBodies[0];
  body.replaceChildren();
  pairs.forEach((pair, i) => {
    const tr = body.insertRow(), th = element("th", String(i + start).padStart(2, "0"));
    th.scope = "row";
    tr.append(th);
    for (const [j,r] of pair.entries()) {
      const value = num(r.values[metric]);
      const title = sideNames[j] + " " + name + " round " + (i+start) +
        ", " + value + " " + unit + ", ledger " + num(r.ledger);
      tr.insertCell().append(explorer("tx", r.hash, title, value));
    }
    const d = BigInt(pair[1].values[metric]) - BigInt(pair[0].values[metric]);
    const gap = element("td", String(Math.abs(pair[0].ledger - pair[1].ledger)));
    gap.title = sideNames[0] + " ledger " + num(pair[0].ledger) + " · " + sideNames[1] + " ledger " + num(pair[1].ledger);
    tr.append(element("td", signed(d), tone(d)), gap);
  });
}
get("period").addEventListener("change", e => { period = Number(e.target.value); chooseMetric(metric); });
get("metric").addEventListener("change", e => chooseMetric(Number(e.target.value)));
get("method").addEventListener("change", e => chooseMethod(Number(e.target.value)));
get("sort").addEventListener("change", renderMethods);
chooseMetric(0);
</script>
</body>
</html>
"""


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="Folder containing the two verified contracts, applied calls and setup records")
    try:
        generate(parser.parse_args().directory)
    except (OSError, ValueError) as exc:
        parser.error(str(exc))
