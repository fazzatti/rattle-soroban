"""Compare ten complete SEP-41 rounds on the standalone protocol-30 Quickstart.

python3 -B sep41.py rust.wasm rattle.wasm > report.json
python3 -B sep41.py --recheck report.json > replay.json

The live run funds disposable accounts, deploys both tokens, then submits 200
calls, including getters. Setup is excluded. Replay needs only the local XDR
CLI and the report. It checks consistency of the evidence, not consensus.
"""

import argparse
import json
import re
import sys
import tempfile
from hashlib import sha256
from pathlib import Path

sys.dont_write_bytecode = True
from allowance import Cli, NETWORK, PASS, deploy, module_hashes, rpc, until
from analysis import ROUNDS, SIDES, require, unique
from receipt_xdr import canonical, fees, measured, raw
from receipts import Ledger
from token_model import ORDER, init, ledger_keys, trial


FIELDS = ("cpu_insn", "mem_byte", "resourceFeeExRent", "resourceFee", "rentFee")
ARGS = {
    "balance": ("id",),
    "approve": ("from", "spender", "amount", "live-until-ledger"),
    "allowance": ("from", "spender"),
    "transfer": ("from", "to", "amount"),
    "transfer_from": ("spender", "from", "to", "amount"),
    "burn": ("from", "amount"),
    "burn_from": ("spender", "from", "amount"),
}


def submit(cli, cfg, step):
    source = "owner" if step.signer == cfg["owner"] else "spender"
    require(step.signer == cfg[source], "unexpected signer")
    args = []
    for name, value in zip(ARGS.get(step.method, ()), step.info(cfg)["args"], strict=True):
        args.extend(["--" + name, value])
    digest = cli.run("contract", "invoke", "--source", source, "--id", cfg[step.side],
                     "--send=yes", *NETWORK, "--", step.method, *args, signing=True)
    tx = until(lambda: rpc("getTransaction", hash=digest), lambda r: r["status"] != "NOT_FOUND")
    require(tx["txHash"] == digest and tx["status"] == "SUCCESS", f"unconfirmed {step.slug} {digest}")
    return {k: tx[k] for k in ("txHash", "status", "ledger", "feeBump", "envelopeXdr",
                                "resultXdr", "resultMetaXdr", "diagnosticEventsXdr") if k in tx}


def key_table(cli, cfg):
    table = {}
    names = ("code", "instance", "owner", "approval", "recipient")
    for side in SIDES:
        for name, key in zip(names, ledger_keys(cfg, side, names), strict=True):
            encoded = cli.key(key)
            table[side, name] = (encoded, sha256(raw(encoded)).hexdigest())
    return table


def snapshot(cli, cfg, keys, states, record, initial):
    # Read the actual starting lifetimes, including cached code on a reused node.
    # The protocol-30 preset uses a 120,960-ledger minimum for new balances.
    expected = {key: (side, name) for (side, name), (key, _) in keys.items()
                if not initial or name in ("code", "instance", "owner")}
    entries = record["entries"]
    require(len(entries) == len(expected) and {e["key"] for e in entries} == set(expected),
            "unexpected ledger entry set")
    data = cli.stream("LedgerEntryData", b"".join(raw(e["xdr"]) for e in entries))
    modules = {}
    for entry, value in zip(entries, data, strict=True):
        side, name = expected[entry["key"]]
        state = states[side]
        ttl = entry["liveUntilLedgerSeq"]
        require(ttl >= record["latestLedger"], "expired entry")
        if initial:
            state.lifetimes[name] = ttl
        require(state.lifetimes[name] == ttl, f"wrong {side} {name} lifetime")
        if name == "code":
            code = value["contract_code"]
            modules[side] = bytes.fromhex(code["code"])
            require(sha256(modules[side]).hexdigest() == cfg["hashes"][side] == code["hash"],
                    "wrong executable")
        else:
            require(value == state.entry(name, state.values[name]), f"wrong {side} {name} data")
    if initial:
        require(module_hashes(cli, modules) == cfg["hashes"], "changed deployed modules")


def decode(cli, batch):
    # One decoder per column per round, bounded to twenty transactions.
    def stream(kind, values):
        values = list(values)
        data = cli.stream(kind, b"".join(map(raw, values))) if values else []
        require(len(data) == len(values), f"wrong {kind} count")
        return data

    envelopes = stream("TransactionEnvelope", (r["envelopeXdr"] for r in batch))
    results = stream("TransactionResult", (r["resultXdr"] for r in batch))
    metas = stream("TransactionMeta", (r["resultMetaXdr"] for r in batch))
    diagnostics = iter(stream("DiagnosticEvent", (d for r in batch for d in r.get("diagnosticEventsXdr", []))))
    for r, env, result, meta in zip(batch, envelopes, results, metas, strict=True):
        require(r["status"] == "SUCCESS" and r["feeBump"] is False, "unexpected transaction status")
        # A V1 envelope with a single Ed25519 signature ends in a 76-byte
        # array. Its preceding bytes include ENVELOPE_TYPE_TX in the preimage.
        data = raw(r["envelopeXdr"])
        require(len(env["tx"]["signatures"]) == 1 and data[-68:-64] == (64).to_bytes(4, "big")
                and sha256(sha256(PASS.encode()).digest() + data[:-76]).hexdigest() == r["txHash"],
                "wrong standalone transaction hash")
        tx, v4 = env["tx"]["tx"], meta["v4"]
        op, = tx["operations"]
        success, = result["result"]["tx_success"]
        applied, = v4["operations"]
        require(op["source_account"] is None and "success" in success["op_inner"]["invoke_host_function"],
                "unexpected operation or source")
        if "diagnosticEventsXdr" in r:
            require([next(diagnostics) for _ in r["diagnosticEventsXdr"]] == v4["diagnostic_events"],
                    "RPC diagnostics differ from V4 metadata")
        metrics = measured(v4["diagnostic_events"])
        resources = tx["ext"]["v1"]["resources"]
        require(metrics["cpu_insn"] <= resources["instructions"], "CPU exceeds declared limit")
        soroban = v4["soroban_meta"]
        fee = fees(int(result["fee_charged"]), soroban["ext"]["v1"], tx)
        # Rent is already included in refundable charges. Exclude it exactly
        # once, and never add the inclusion fee to the resource comparison.
        row = dict(hash=r["txHash"], ledger=r["ledger"], signer=tx["source_account"],
                   result=soroban["return_value"],
                   sequence=int(tx["seq_num"]), cpu_insn=metrics["cpu_insn"], mem_byte=metrics["mem_byte"],
                   resourceFee=fee["resourceFee"], rentFee=fee["rentFee"],
                   resourceFeeExRent=fee["resourceFee"] - fee["rentFee"])
        yield row, (op["body"]["invoke_host_function"], resources["footprint"],
                    soroban["return_value"], applied)


def totals(rows):
    return {side: {k: sum(r[k] for r in rows if r["side"] == side) for k in FIELDS} for side in SIDES}


def benchmark(cli, paths, saved, rounds, *, wide=False):
    if cli.offline:
        wide = saved.get("wide", False)
        require(type(wide) is bool, "invalid wide workload marker")
    require(type(rounds) is int and 2 <= rounds <= len(ROUNDS), "expected 2 to 10 rounds")
    version = cli.run("version", "--only-version")
    require(version == "30.1.0", "expected Stellar CLI 30.1.0")
    evidence = saved["evidence"] if cli.offline else {}
    network = evidence["getNetwork"] if cli.offline else rpc("getNetwork")
    require(network["passphrase"] == PASS and network["protocolVersion"] == 30, "wrong Quickstart network")
    if cli.offline:
        cfg = saved["deployments"]
    else:
        cfg = deploy(cli, paths)
        cfg["recipient"] = cli.account("recipient")
    require(cfg["rust"] != cfg["rattle"] and all(re.fullmatch("C[A-Z2-7]{55}", cfg[s]) for s in SIDES),
            "expected distinct token contracts")
    keys = key_table(cli, cfg)

    def observe(phase):
        if cli.offline:
            return evidence["getLedgerEntries"][phase]
        return rpc("getLedgerEntries", keys=[key for key, _ in keys.values()])

    initial = observe("initial")
    last = initial["latestLedger"]
    # Equal expiry for both sides, beyond the 720-ledger temporary minimum.
    cfg = dict(cfg, expiry=last + 10_000)
    states = {s: Ledger(cfg, keys, s) for s in SIDES}
    for s in SIDES:
        states[s].values.update(init(cfg, s))
    snapshot(cli, cfg, keys, states, initial, True)
    steps = (step for step in trial(cfg, wide=wide) if step.turn <= rounds)
    rows, receipts, sequences = [], [], {}
    for turn in ROUNDS[:rounds]:
        print(f"{'Checking' if cli.offline else 'Applying'} round {turn}/{rounds}", file=sys.stderr, flush=True)
        group = [next(steps) for _ in range(len(ORDER) * len(SIDES))]
        if cli.offline:
            batch = evidence["getTransaction"][len(receipts):len(receipts) + len(group)]
        else:
            batch = [submit(cli, cfg, step) for step in group]
        for step, (row, details) in zip(group, decode(cli, batch), strict=True):
            require(step.turn == turn and row["ledger"] >= last, "out of order transaction")
            last = row["ledger"]
            account, seq = row["signer"], row["sequence"]
            require(seq == sequences.get(account, seq - 1) + 1, "nonconsecutive signer sequence")
            sequences[account] = seq
            # Verifies the signed arguments, source authorization, footprint,
            # result, ordered events, old and new storage values and TTL changes.
            states[step.side].apply(step, row, details)
            rows.append(row)
        receipts.extend(batch)
    require(next(steps, None) is None and len(rows) == len({r["hash"] for r in rows}) == 20 * rounds,
            "incomplete or duplicate workload")
    final = observe("final")
    require(last <= final["latestLedger"] <= cfg["expiry"], "stale or expired final state")
    snapshot(cli, cfg, keys, states, final, False)
    capture = dict(getNetwork={k: network[k] for k in ("passphrase", "protocolVersion")},
                   getTransaction=receipts, getLedgerEntries=dict(initial=initial, final=final))
    by_method = {m: totals([r for r in rows if r["method"] == m]) for m in ORDER}
    report = dict(network=PASS, protocol=30, cli=version, deployments=cfg, rounds=rounds,
                  totals=totals(rows), methodTotals=by_method, rows=rows, evidence=capture)
    if wide:
        report["wide"] = True
    if cli.offline:
        require(canonical(report) == canonical(saved), "recomputed measurements differ from report")
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rust", type=Path, nargs="?")
    parser.add_argument("rattle", type=Path, nargs="?")
    parser.add_argument("--recheck", type=Path)
    parser.add_argument("--wide", action="store_true",
                        help="stress boxed allowances and muxed IDs near the i128 and u64 maxima")
    parser.add_argument("--rounds", type=int, choices=range(2, 11), help="default 10, use 2 for a plain and a muxed transfer")
    options = parser.parse_args()
    if options.recheck:
        if options.rust or options.rattle or options.rounds or options.wide:
            parser.error("--recheck takes no modules or workload overrides")
        paths = None
        saved = json.loads(options.recheck.read_text(encoding="utf-8"), object_pairs_hook=unique)
    else:
        if not options.rust or not options.rattle:
            parser.error("supply the Rust and Rattle Wasms, or --recheck REPORT")
        paths = {s: getattr(options, s).resolve(strict=True) for s in SIDES}
        saved = None
    with tempfile.TemporaryDirectory(prefix="sep41-") as directory:
        rounds = saved["rounds"] if options.recheck else options.rounds or len(ROUNDS)
        print(json.dumps(benchmark(Cli(directory, bool(options.recheck)), paths, saved, rounds,
                                   wide=options.wide), indent=2))
