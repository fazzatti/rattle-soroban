"""Offline Testnet replay of two SEP-41 deployments, 100 pairs and 10 readbacks.

Run python3 -B examples/sep41/paired.py CAPTURE with Stellar CLI 30.1.0.
Only the selected receipts are in scope. The two deployments can be separated
by other account activity. No RPC, signing or access to the original runs.
"""

import argparse
import json
import os
from pathlib import Path

import dashboard
from analysis import ROUNDS, SIDES, require
from artifacts import describe
from receipt_xdr import PASS, canonical, decode, read, unpack
from receipts import Ledger, horizon, key_table, snapshot
from token_model import ORDER, Step, addr, amount, fields, trial


REMAINING = 43_999_990
ACCESS = (
    "footprintReadOnly", "footprintReadWrite", "read_entry", "write_entry",
    "ledger_read_byte", "ledger_write_byte", "read_key_byte", "write_key_byte",
    "read_code_byte", "write_code_byte", "read_data_byte", "write_data_byte",
    "max_rw_key_byte", "max_rw_data_byte", "max_rw_code_byte",
)


def settings(directory):
    cfg = read(directory / "settings.json")
    network = read(directory / "getNetwork.json")
    require(network["passphrase"] == PASS and network["protocolVersion"] == 30, "wrong network")
    require(set(cfg) == {*SIDES, "owner", "spender", "recipient", "expiry", "sizes", "hashes"}
            and set(cfg["hashes"]) == set(cfg["sizes"]) == set(SIDES), "wrong deployment settings")
    require(cfg["rust"] != cfg["rattle"] and len(set(cfg["hashes"].values())) == 2,
            "expected different contracts and Wasm binaries")
    require(type(cfg["expiry"]) is int and 0 < cfg["expiry"] < 2**32, "invalid expiry")
    specs = [describe(s, cfg, (directory / f"{s}.wasm").read_bytes())[0] for s in SIDES]
    names = {v["function_v0"]["name"] for v in specs[0] if "function_v0" in v}
    require(specs[0] == specs[1] and len(specs[0]) == 17 and names == {"__constructor", *ORDER},
            "different or incomplete SEP-41 interfaces")
    return cfg


def readback(cfg):
    for turn in ROUNDS:
        for side in SIDES:
            yield Step("allowance", side, turn, cfg["owner"],
                       [addr(cfg["owner"]), addr(cfg["spender"])], amount(REMAINING),
                       [], {}, ["instance", "code", "approval"])


def selection(directory, cfg, phase):
    extra = phase == "readback"
    folder = directory / "readback" if extra else directory
    plans = dashboard.rows(directory, "readback-plan" if extra else "plan")
    steps = list(readback(cfg) if extra else trial(cfg))
    require(len(plans) == len(steps) == (20 if extra else 200), f"incomplete {phase} plan")
    expected = {f"{s.slug}.json" for s in steps}
    for kind in ("claims", "receipts"):
        require({p.name for p in (folder / kind).glob("*.json")} == expected, f"wrong {phase} {kind}")

    # A plan can rotate the first implementation within a pair. This matters
    # for the retained readbacks, which are a subset of a larger rotation.
    results = decode("ScVal", (p["expected"] for p in plans))
    by_key = {(s.turn, s.method, s.side): s for s in steps}
    for expected, plan, result in zip(steps, plans, results, strict=True):
        step = by_key.pop((expected.turn, expected.method, plan["side"]), None)
        require(step is not None and result == step.result and
                canonical(plan) == canonical(dict(step.info(cfg), expected=plan["expected"])),
                f"wrong {phase} plan for {expected.method} round {expected.turn}")
        name = f"{step.slug}.json"
        receipt = read(folder / "receipts" / name)
        claim = read(folder / "claims" / name)
        require(canonical(claim) == canonical(dict(hash=receipt["txHash"], call=plan)),
                f"wrong {phase} claim for {step.slug}")
        yield step, plan["expected"], receipt
    require(not by_key, f"missing {phase} calls")


def position(receipt):
    ledger, index = receipt["ledger"], receipt["applicationOrder"]
    require(type(ledger) is int and ledger > 0 and type(index) is int and index > 0,
            "invalid application position")
    return ledger, index


def schedule(directory, cfg):
    installs = [(s, kind) for s in SIDES for kind in ("upload", "deploy")]
    paths = [directory / "setup" / f"{s}-{kind}.json" for s, kind in installs]
    require(set(paths) == set((directory / "setup").glob("*.json")), "wrong setup receipts")
    previous, calls = {}, []
    for (side, method), path in zip(installs, paths, strict=True):
        receipt = read(path)
        order = position(receipt)
        require(order > previous.get(side, (0, 0)), "deployment precedes upload")
        previous[side] = order
        calls.append(("setup", side, method, None, receipt))

    # The original two-sided plan is interleaved, but one implementation
    # may have been run later. Preserve each token's complete method order.
    for step, expected, receipt in selection(directory, cfg, "workload"):
        order = position(receipt)
        require(order > previous[step.side], f"out of order workload {step.slug}")
        previous[step.side] = order
        calls.append(("workload", step.side, step, expected, receipt))
    last = max(previous.values())
    for step, expected, receipt in selection(directory, cfg, "readback"):
        order = position(receipt)
        require(order > last, f"out of order readback {step.slug}")
        last = order
        calls.append(("readback", step.side, step, expected, receipt))
    require(len({c[-1]["txHash"] for c in calls}) == len({position(c[-1]) for c in calls}) == 224,
            "duplicate transaction hash or ledger position")
    return sorted(calls, key=lambda c: position(c[-1]))


def normalized(cfg, side, footprint):
    # Ledger.setup/apply already checked every namespace, key and access
    # mode against the independent model. Replace only these two identifiers.
    def key(value):
        if "contract_code" in value:
            require(value["contract_code"]["hash"] == cfg["hashes"][side], "wrong code key")
            return {"contract_code": dict(value["contract_code"], hash="$wasm")}
        data = value["contract_data"]
        require(data["contract"] == cfg[side], "wrong data namespace")
        return {"contract_data": dict(data, contract="$token")}

    return {mode: sorted(map(key, footprint[mode]), key=canonical)
            for mode in ("read_only", "read_write")}


def changes(row, before, after):
    result = {}
    for name, until in after.items():
        if before.get(name) == until:
            continue
        # A newly created entry covers the application ledger itself.
        old = before.get(name)
        ledger = row["ledger"]
        result[name] = dict(ledger=ledger, previous=old, liveUntil=until,
                            afterCall=until - ledger, added=until - (old if old is not None else ledger - 1))
    return result


def storage_audit(cfg, pairs, gaps, final):
    groups, ttls = {}, []
    for (phase, method, turn), sides in pairs.items():
        (a, left, old), (b, right, new) = (sides[s] for s in SIDES)
        require(left == right, f"different {phase} footprints for {method}")
        counters = {s: {k: sides[s][0]["metrics"][k] for k in ACCESS} for s in SIDES}
        if phase != "setup":
            require(counters["rust"] == counters["rattle"], f"different storage access for {method}")
            require(all(a[k] == b[k] for k in ("signer", "args", "result", "events")),
                    f"different matched effects for {phase} {method}")
            counters = counters["rust"]
        # Group only exactly identical footprints and per-call measurements.
        sample = dict(phase=phase, method=method, footprint=left, counters=counters)
        groups.setdefault(canonical(sample), dict(sample, rounds=[]))["rounds"].append(turn)
        require(old.keys() == new.keys(), f"different TTL changes for {method}")
        for name, rust in old.items():
            rattle = new[name]
            require((rust["previous"] is None) == (rattle["previous"] is None), "different TTL actions")
            delta = {k: rattle[k] - rust[k] for k in ("ledger", "liveUntil", "afterCall", "added")}
            ttls.append(dict(phase=phase, method=method, round=turn, entry=name,
                             rust=rust, rattle=rattle, rattleMinusRust=delta))
    return dict(network=PASS, expiry=cfg["expiry"], hashes=cfg["hashes"], finalLedger=final,
                contracts={s: cfg[s] for s in SIDES},
                matchedPairs=dict(setup=2, workload=100, readback=10), skippedSourceSequences=gaps,
                access=list(groups.values()), lifetimes=ttls)


def replay(directory):
    cfg = settings(directory)
    keys = key_table(cfg)
    states = {s: Ledger(cfg, keys, s) for s in SIDES}
    calls = schedule(directory, cfg)
    decoded = unpack([c[-1] for c in calls])
    phases = {name: [] for name in ("setup", "workload", "readback")}
    sequences, gaps, pairs, rows = {}, {}, {}, []
    for (phase, side, action, expected, _), (row, details) in zip(calls, decoded, strict=True):
        account, seq = row["signer"], row["sequence"]
        previous = sequences.get(account, seq - 1)
        require(seq > previous, "non-increasing signer sequence")
        gaps[account] = gaps.get(account, 0) + seq - previous - 1
        sequences[account] = seq
        state = states[side]
        before = state.lifetimes.copy()
        if phase == "setup":
            state.setup(action, row, details)
        else:
            row["result"] = expected
            state.apply(action, row, details)
        fp = normalized(cfg, side, details[1])
        pair = pairs.setdefault((phase, row["method"], row["round"]), {})
        require(side not in pair, "duplicate side in pair")
        pair[side] = row, fp, changes(row, before, state.lifetimes)
        phases[phase].append(row)
        rows.append(row)

    for name in ("owner", "recipient", "approval"):
        require(states["rust"].values[name] == states["rattle"].values[name], f"different final {name}")
    require(states["rust"].values["approval"] ==
            fields(amount=amount(REMAINING), live_until_ledger={"u32": cfg["expiry"]}),
            "unexpected final allowance")
    horizon(rows, read(directory / "horizon.json"))
    snapshot(directory, keys, states, rows[-1]["ledger"])
    final = read(directory / "final-ledger.json")["latestLedger"]
    require(all(ttl >= final for state in states.values() for ttl in state.lifetimes.values()),
            "ledger snapshot includes expired entries")
    audit = storage_audit(cfg, pairs, gaps, final)
    # All input checks precede regeneration. Keep raw applied fee components
    # in the JSONL. Only the dashboard and CSV project resource fees ex rent.
    for name, data in phases.items():
        (directory / f"{name}.jsonl").write_text("".join(canonical(r) + "\n" for r in data),
                                                encoding="utf-8")
    (directory / "storage-audit.json").write_text(json.dumps(audit, indent=2) + "\n", encoding="utf-8")
    dashboard.generate(directory)
    print("Verified 224 Testnet transactions, 110 matched calls and 10 final ledger entries")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    bundled = Path(__file__).resolve().parents[2] / "target/sdk-tools/bin/stellar"
    if bundled.is_file():
        os.environ.setdefault("STELLAR_CLI", str(bundled))
    replay(args.directory)
