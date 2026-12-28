"""Read-only Testnet evidence capture. No seeds, signing or broadcast."""

import argparse
import json
import subprocess
from pathlib import Path

from analysis import public_key, require
from receipt_xdr import PASS, canonical, read
from receipts import key_table
from token_model import trial


RPC = "https://soroban-testnet.stellar.org"
HORIZON = "https://horizon-testnet.stellar.org"


def request(url, payload=None):
    args = ["curl", "--fail", "--silent", "--show-error", "--max-time", "60", "--retry", "3"]
    if payload is not None:
        args += ["-H", "Content-Type: application/json", "--data", canonical(payload)]
    return json.loads(subprocess.check_output([*args, url]))


def rpc(method, **params):
    data = request(RPC, {"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
    require("result" in data and "error" not in data, f"{method} failed")
    return data["result"]


def save(directory, name, data):
    path = directory / f"{name}.json"
    with path.open("x", encoding="utf-8") as f:
        print(canonical(data), file=f)


def setup(directory, txs):
    network = rpc("getNetwork")
    require(network["passphrase"] == PASS and network["protocolVersion"] == 30, "wrong network")
    (directory / "setup").mkdir(exist_ok=True)
    for key in ["getNetwork", "getLatestLedger", "getVersionInfo", "getFeeStats"]:
        if not (directory / f"{key}.json").exists():
            save(directory, key, rpc(key))
    for label, h in zip(["rust-upload", "rust-deploy", "rattle-upload", "rattle-deploy"], txs, strict=True):
        path = directory / "setup" / f"{label}.json"
        if path.exists():
            require(read(path)["txHash"] == h, "different deployment already recorded")
            continue
        receipt = rpc("getTransaction", hash=h)
        require(receipt["status"] == "SUCCESS" and receipt["txHash"] == h, f"unconfirmed {label}")
        save(directory, f"setup/{label}", receipt)


def finish(directory):
    cfg = read(directory / "settings.json")
    network = rpc("getNetwork")
    require(network["passphrase"] == PASS and network["protocolVersion"] == 30, "wrong network")
    receipts = [read(p) for p in (directory / "setup").glob("*.json")]
    require(len(receipts) == 4, "need all setup receipts")
    receipts += [read(directory / "receipts" / f"{step.slug}.json") for step in trial(cfg)]
    expected = {r["txHash"] for r in receipts if r["status"] == "SUCCESS"}
    require(len(expected) == 204, "expected 204 distinct successful transactions")
    path = directory / "final-ledger.json"
    if not path.exists():
        entries = rpc("getLedgerEntries", keys=[v[0] for v in key_table(cfg).values()])
        require(entries["latestLedger"] >= max(r["ledger"] for r in receipts)
                and len(entries["entries"]) == 10, "incomplete or stale ledger response")
        save(directory, "final-ledger", entries)

    # Keep only the public fields needed to check sequence, inclusion and fees.
    history = {}
    for k in ("owner", "spender"):
        account = cfg[k]
        require(public_key(account), "invalid public source")
        url = f"{HORIZON}/accounts/{account}/transactions?limit=200&order=desc&include_failed=true"
        rows = request(url)["_embedded"]["records"]
        require(len(rows) < 200, "use new, dedicated Testnet accounts for the experiment")
        for tx in rows:
            if tx["source_account"] != account:
                continue  # the account's original Friendbot funding
            require(tx["hash"] in expected and tx["hash"] not in history, "unexpected transaction history")
            history[tx["hash"]] = {k: tx[k] for k in (
                "source_account", "source_account_sequence", "fee_charged", "ledger",
                "created_at", "operation_count", "successful", "max_fee",
            )}
    require(set(history) == expected, "wait for Horizon to index all confirmed transactions")
    if not (directory / "horizon.json").exists():
        save(directory, "horizon", history)
    print(f"Captured ten final ledger entries and {len(history)} independent Horizon records")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--setup", nargs=4, metavar=("RUST_UPLOAD", "RUST_DEPLOY", "RATTLE_UPLOAD", "RATTLE_DEPLOY"))
    mode.add_argument("--finish", action="store_true")
    opts = parser.parse_args()
    if opts.setup:
        setup(opts.directory, opts.setup)
    else:
        finish(opts.directory)
