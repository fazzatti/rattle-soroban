"""Combine retained Rust receipts and a fresh Rattle run on Stellar Testnet.

Read-only network access for final entries and public Horizon observations.
Never signs, submits or updates the source captures. Use paired.py to replay
the resulting two-contract folder without network access.
"""

import argparse
import os
from pathlib import Path
import shutil
import tempfile

from analysis import public_key, require
from capture import HORIZON, request, rpc, save
from paired import readback, replay, schedule, settings
from receipt_xdr import PASS, read
from receipts import key_table
from token_model import trial


def select(reference, run, out):
    previous, cfg = (read(folder / "settings.json") for folder in (reference, run))
    require(all(cfg[key] == previous[key] for key in ("owner", "spender", "recipient", "rust", "expiry")),
            "the Rust contract, signers, recipient and absolute expiry must match")
    require(all(cfg[key]["rust"] == previous[key]["rust"] for key in ("sizes", "hashes")),
            "Rust code changed")
    require(read(run / "claims/scope") == "candidate", "expected a completed Rattle workload")
    for name in ("settings.json", "getNetwork.json", "getLatestLedger.json", "getVersionInfo.json",
                 "plan.jsonl", "readback-plan.jsonl", "rattle.wasm"):
        shutil.copyfile(run / name, out / name)
    shutil.copyfile(reference / "rust.wasm", out / "rust.wasm")
    settings(out)
    (out / "setup").mkdir()
    for side, folder in (("rust", reference), ("rattle", run)):
        for method in ("deploy", "upload"):
            path = Path("setup", f"{side}-{method}.json")
            shutil.copyfile(folder / path, out / path)
    for prefix, steps in [(Path(), list(trial(cfg))), (Path("readback"), list(readback(cfg)))]:
        for kind in ["receipts", "claims"]:
            (out / prefix / kind).mkdir(parents=True)
            for step in steps:
                path = prefix / kind / (step.slug + ".json")
                source = reference if step.side == "rust" and not prefix.parts else run
                shutil.copyfile(source / path, out / path)
    return cfg, schedule(out, cfg)


def complete(reference, run, out):
    cfg, calls = select(reference, run, out)
    saved = read(reference / "horizon.json")
    network = rpc("getNetwork")
    require(network["passphrase"] == PASS and network["protocolVersion"] == 30, "wrong network")
    entries = rpc("getLedgerEntries", keys=[v[0] for v in key_table(cfg).values()])
    require(len(entries["entries"]) == 10 and entries["latestLedger"] >= calls[-1][-1]["ledger"],
            "stale or incomplete final ledger")
    save(out, "final-ledger", entries)
    history, fresh = {}, set()
    for phase, side, _, _, receipt in calls:
        tx = receipt["txHash"]
        if side == "rust" and phase != "readback":
            history[tx] = saved[tx]
        else:
            fresh.add(tx)
    require(len(history) == 102 and len(fresh) == 122, "unexpected workload split")
    # Select the exact new receipts. The two Testnet accounts may have
    # earlier activity. Replay reports sequence gaps and checks every fee.
    for role in ("owner", "spender"):
        account = cfg[role]
        require(public_key(account), "bad public account")
        url = f"{HORIZON}/accounts/{account}/transactions?limit=200&order=desc&include_failed=true"
        for record in request(url)["_embedded"]["records"]:
            tx = record["hash"]
            if record["source_account"] == account and tx in fresh:
                history[tx] = {k: record[k] for k in (
                    "source_account", "source_account_sequence", "fee_charged", "ledger",
                    "created_at", "operation_count", "successful", "max_fee",
                )}
    require(len(history) == 224, "Horizon must have indexed all 122 fresh transactions")
    save(out, "horizon", history)
    replay(out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference", type=Path)
    parser.add_argument("run", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    pinned = Path(__file__).resolve().parents[2] / "target/sdk-tools/bin/stellar"
    if pinned.is_file():
        os.environ.setdefault("STELLAR_CLI", str(pinned))
    require(not args.output.exists(), "use a new comparison folder")
    with tempfile.TemporaryDirectory(prefix="paired-", dir=args.output.parent) as temp:
        staging = Path(temp) / "selected"
        staging.mkdir()
        complete(args.reference, args.run, staging)
        staging.rename(args.output)
