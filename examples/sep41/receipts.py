"""Check the whole trial against token_model.py, then export the comparison rows."""

import argparse
import csv
import hashlib
import json
import os
import subprocess
from datetime import datetime
from pathlib import Path

from analysis import SIDES, require, unique
from receipt_xdr import PASS, canonical, decode, raw, read, unpack
from token_model import ISSUE, addr, amount, event, fields, init, ledger_keys, trial


def key_table(cfg, sides=SIDES):
    # Core names a TTL record by the hash of the XDR ledger key it covers.
    table = {}
    for side in sides:
        for name in ("code", "instance", "owner", "approval", "recipient"):
            key, = ledger_keys(cfg, side, [name])
            cli = os.environ.get("STELLAR_CLI", "stellar")
            proc = subprocess.run([cli, "--no-cache", "xdr", "encode", "--type", "LedgerKey"],
                                  input=canonical(key).encode(), capture_output=True, check=True)
            encoded = proc.stdout.strip().decode()
            table[side, name] = (encoded, hashlib.sha256(raw(encoded)).hexdigest())
    return table


def footprint(actual, cfg, side, reads, writes):
    for name, keys in [("read_only", reads), ("read_write", writes)]:
        expected = ledger_keys(cfg, side, keys)
        require(sorted(map(canonical, expected)) == sorted(map(canonical, actual[name])),
                f"unexpected {name} footprint")


def check_events(actual, cfg, side, expected):
    require(actual == [
        {"ext": "v0", "contract_id": cfg[side], "type": "contract", "body": {"v0": body}}
        for body in expected
    ], "wrong event origin, type, topics, data or order")
    return [canonical(a["body"]["v0"]) for a in actual]


def source_auth(actual, fn=None):
    expected = [] if fn is None else [
        {"credentials": "source_account",
         "root_invocation": {"function": fn, "sub_invocations": []}}
    ]
    require(actual == expected, "unexpected authorization")


class Ledger:
    """Replay actual ledger diffs, including old values, TTL updates and creation."""

    def __init__(self, cfg, keys, side):
        self.cfg, self.side = cfg, side
        self.values, self.lifetimes = {}, {}
        self.hashes = {k: digest for (s, k), (_, digest) in keys.items() if side == s}

    def entry(self, name, val):
        key, = ledger_keys(self.cfg, self.side, [name])
        return {"contract_data": dict(key["contract_data"], ext="v0", val=val)}

    def diff(self, changes, writes, expires, code=None):
        expected = []
        for name, val in writes.items():
            if name in self.values:
                expected.append(("state", self.entry(name, self.values[name])))
                kind = "updated"
            else:
                kind = "created"
            expected.append((kind, self.entry(name, val)))
        for name, seq in expires.items():
            key = self.hashes[name]
            if name in self.lifetimes:
                expected.append(("state", {"ttl": {"key_hash": key, "live_until_ledger_seq": self.lifetimes[name]}}))
                kind = "updated"
            else:
                kind = "created"
            expected.append((kind, {"ttl": {"key_hash": key, "live_until_ledger_seq": seq}}))

        observed, costs = [], None
        for change in changes:
            (action, info), = change.items()
            data = info["data"]
            if "contract_code" in data:
                record = data["contract_code"]
                require(code is not None and costs is None and action == "created"
                        and record["hash"] == self.cfg["hashes"][self.side]
                        and record["code"] == code, "unexpected code change")
                costs = record["ext"]["v1"]["cost_inputs"]
            else:
                observed.append((action, data))
        require((costs is None) == (code is None), "missing uploaded code")
        require(sorted(map(canonical, expected)) == sorted(map(canonical, observed)),
                "unexpected contract storage or TTL change")
        self.values.update(writes)
        self.lifetimes.update(expires)
        return costs

    def setup(self, kind, row, details):
        cfg, side = self.cfg, self.side
        fn, fp, result, op = details
        source, h, ledger = cfg["owner"], cfg["hashes"][side], row["ledger"]
        require(row["signer"] == source, "unexpected deployment signer")
        row.update(side=side, method=kind, round=0, result=canonical(result))
        # These fresh entries use Testnet's initial 120,960-ledger persistent TTL.
        minimum = ledger + 120_959
        if kind == "upload":
            wasm = fn["host_function"]["upload_contract_wasm"]
            blob = bytes.fromhex(wasm)
            require(len(blob) == cfg["sizes"][side] and hashlib.sha256(blob).hexdigest() == h
                    and result == {"bytes": h}, "upload hash, length or return mismatch")
            footprint(fp, cfg, side, [], ["code"])
            source_auth(fn["auth"])
            row["args"] = [h]
            row["events"] = check_events(op["events"], cfg, side, [])
            row["costInputs"] = self.diff(op["changes"], {}, {"code": minimum}, wasm)
        else:
            create = fn["host_function"]["create_contract_v2"]
            require(create["contract_id_preimage"]["address"]["address"] == source
                    and create["executable"] == {"wasm": h}
                    and create["constructor_args"] == [addr(source)]
                    and result == addr(cfg[side]), "unexpected constructor or deployed contract")
            footprint(fp, cfg, side, ["code"], ["instance", "owner"])
            source_auth(fn["auth"], {"create_contract_v2_host_fn": create})
            row["args"] = [source]
            row["events"] = check_events(op["events"], cfg, side,
                                         [event("mint", [source], fields(amount=amount(ISSUE)))])
            self.diff(op["changes"], init(cfg, side), {"instance": minimum, "owner": minimum})
        return row

    def apply(self, step, row, details):
        fn, fp, result, op = details
        cfg, side = self.cfg, self.side
        require(row["signer"] == step.signer, "unexpected source")
        require(result == step.result, "wrong return value")
        invocation = {"contract_address": cfg[side], "function_name": step.method, "args": step.args}
        require(fn["host_function"] == {"invoke_contract": invocation}, "wrong contract, method or arguments")
        source_auth(fn["auth"], {"contract_fn": invocation} if step.authorized else None)
        footprint(fp, cfg, side, step.reads, step.writes)
        row["events"] = check_events(op["events"], cfg, side, step.events)

        expires = {}
        if step.turn == 1:
            # Existing balances are renewed when first read. A new recipient
            # gets the network minimum until the first subsequent transfer.
            if step.method == "approve":
                expires["approval"] = cfg["expiry"]
            elif step.method == "balance":
                expires["owner"] = row["ledger"] + 518_400
            elif step.method == "transfer":
                expires["recipient"] = row["ledger"] + 120_959
            elif step.method == "transfer_from":
                expires["recipient"] = row["ledger"] + 518_400
        require(row["ledger"] <= cfg["expiry"], "workload outlived approval")
        self.diff(op["changes"], step.writes, expires)
        row.update(step.info(cfg))
        return row


def snapshot(directory, keys, states, ledger):
    final = read(directory / "final-ledger.json")
    require(final["latestLedger"] >= ledger, "final snapshot predates calls")
    entries = final["entries"]
    require(len(entries) == len(keys), "missing final ledger entries")
    data = decode("LedgerEntryData", (entry["xdr"] for entry in entries))
    records = {entry["key"]: (val, entry["liveUntilLedgerSeq"]) for entry, val in zip(entries, data)}
    for (side, field), (encoded, _) in keys.items():
        state = states[side]
        value, ttl = records[encoded]
        require(ttl == state.lifetimes[field], "lifetime differs in final ledger")
        if field == "code":
            code = value["contract_code"]
            h = hashlib.sha256(bytes.fromhex(code["code"])).hexdigest()
            require(h == code["hash"] == state.cfg["hashes"][side], "changed executable")
        else:
            require(value == state.entry(field, state.values[field]), "value differs in final ledger")


def horizon(rows, records):
    require({row["hash"] for row in rows} == set(records), "different Horizon transaction set")
    for row in rows:
        tx = records[row["hash"]]
        metrics = row["metrics"]
        timestamp = datetime.fromisoformat(tx["created_at"].replace("Z", "+00:00"))
        require(tx["successful"] is True and tx["operation_count"] == 1
                and row["signer"] == tx["source_account"]
                and row["sequence"] == int(tx["source_account_sequence"])
                and row["ledger"] == tx["ledger"] and row["createdAt"] == int(timestamp.timestamp())
                and metrics["feeCharged"] == int(tx["fee_charged"])
                and metrics["budgetResourceFee"] + metrics["budgetInclusionFee"] == int(tx["max_fee"]),
                f"Horizon differs for {row['hash']}")


def write_rows(directory, name, rows):
    with (directory / f"{name}.jsonl").open("w", encoding="utf-8") as f:
        for row in rows:
            print(canonical(row), file=f)
    head = ["round", "method", "side", "ledger", "createdAt", "hash", "explorer", "signer",
            "sequence", "args", "result", "events"]
    with (directory / f"{name}.csv").open("w", encoding="utf-8", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=[*head, *sorted(rows[0]["metrics"])])
        writer.writeheader()
        for row in rows:
            values = {k: canonical(row[k]) if isinstance(row[k], list) else row[k] for k in head}
            writer.writerow({**values, **row["metrics"]})


def audit(directory, progress=False):
    cfg = read(directory / "settings.json")
    network = read(directory / "getNetwork.json")
    require(network["passphrase"] == PASS and network["protocolVersion"] == 30, "unexpected network")
    require(cfg["rust"] != cfg["rattle"], "expected distinct deployments")
    keys = key_table(cfg)
    states = {side: Ledger(cfg, keys, side) for side in SIDES}
    steps = list(trial(cfg))
    plan = [json.loads(line, object_pairs_hook=unique)
            for line in (directory / "plan.jsonl").read_text(encoding="utf-8").splitlines()]
    require(len(plan) == len(steps) == 200, "invalid plan size")
    expected = decode("ScVal", (p["expected"] for p in plan))
    for step, info, result in zip(steps, plan, expected):
        require({**step.info(cfg), "expected": info["expected"]} == info and result == step.result,
                f"wrong workload for {step.slug}")

    setup = [(side, kind) for side in SIDES for kind in ("upload", "deploy")]
    paths = [directory / "setup" / f"{side}-{kind}.json" for side, kind in setup]
    require(set(paths) == set((directory / "setup").glob("*.json")), "unexpected setup set")
    receipts = [read(p) for p in paths]
    pending = [directory / "receipts" / f"{s.slug}.json" for s in steps]
    if progress:
        count = next((i for i, p in enumerate(pending) if not p.is_file()), len(steps))
        steps, pending = steps[:count], pending[:count]
    else:
        require(set(pending) == set((directory / "receipts").glob("*.json")), "unexpected receipt set")
        require({p.name for p in pending} == {p.name for p in (directory / "claims").glob("*.json")},
                "unreconciled claims")
    receipts += [read(p) for p in pending]
    require(len({r["txHash"] for r in receipts}) == len(receipts), "repeated transaction")
    require([r["ledger"] for r in receipts] == sorted(r["ledger"] for r in receipts), "out of order")
    decoded = list(unpack(receipts))
    require(len(decoded) == len(receipts), "incomplete receipt decoding")
    sequences = {}
    for row, _ in decoded:
        account, seq = row["signer"], row["sequence"]
        require(seq == sequences.get(account, seq - 1) + 1, "unexpected gap in source sequence")
        sequences[account] = seq

    installation = []
    for (side, kind), (row, details) in zip(setup, decoded):
        installation.append(states[side].setup(kind, row, details))

    rows = []
    for i, (step, (row, details)) in enumerate(zip(steps, decoded[4:], strict=True)):
        try:
            claim = read(directory / "claims" / f"{step.slug}.json")
            require(claim == {"hash": row["hash"], "call": plan[i]}, "claim differs from plan or receipt")
            row["result"] = plan[i]["expected"]  # Decoded above and compared with actual ScVal below.
            rows.append(states[step.side].apply(step, row, details))
        except (ValueError, KeyError) as e:
            raise ValueError(f"{step.slug}: {e}") from e
    if not progress:
        snapshot(directory, keys, states, rows[-1]["ledger"])
        horizon(installation + rows, read(directory / "horizon.json"))
        write_rows(directory, "setup", installation)
        write_rows(directory, "rows", rows)
        (directory / "state.json").write_text(json.dumps({
            s: {"values": st.values, "liveUntil": st.lifetimes} for s, st in states.items()
        }, indent=2) + "\n", encoding="utf-8")
    print(f"Verified {len(installation)} setup and {len(rows)} applied calls" +
          (" so far, no files generated" if progress else " and the final ledger snapshot"))
    return installation, rows


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--check-progress", action="store_true", help="check only the captured prefix, no report")
    args = parser.parse_args()
    audit(args.directory, args.check_progress)
