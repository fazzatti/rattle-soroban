"""Compare *freshly proved and replayed* examples with the reviewed inventory.

Use after compiler/tests/verify_examples.py. This is a regression check.
It cannot prove a contract or authenticate an untrusted proof directory.
"""
import argparse
import difflib
import hashlib
import json
from pathlib import Path


BASELINE = Path(__file__).with_name("example-proofs.json")
CONTRACTS = ("token", "vault", "rwa", "policy", "collectible")


def sha(data):
    return hashlib.sha256(data).hexdigest()


def identity(value):
    return sha(json.dumps(value, sort_keys=True, separators=(",", ":")).encode())


def measure(folder, name):
    root = folder / name
    receipt = json.loads((root / "receipt.json").read_bytes())
    inv = receipt["inventory"]
    index = (root / "queries.json").read_bytes()
    wasm = sha((folder / (name + ".wasm")).read_bytes())
    if (receipt["status"] != "proved" or receipt["stages"] != ["source projection", "lifted Wasm"]
            or inv["optimization"] != folder.name or sha(index) != receipt["queries_sha256"]
            or inv["wasm_sha256"] != wasm):
        raise ValueError(f"{folder.name}/{name} needs a fresh, matching proof")
    data = json.loads(index)
    units = data["units"].values()
    writers = sorted({u["method"] for u in units if u["writes"] or u["renews"]})
    # Commit to the expanded, typed rules in order. Exclude source line
    # numbers, solver witnesses, paths, timestamps and platform binaries.
    scope = {k: inv[k] for k in ("protocol", "host_model", "sdk", "profile", "source_prover",
                                 "abi_sha256", "schema_sha256", "assumptions", "dependencies")}
    scope["invariants"] = [r["id"] for r in inv["invariants"]]
    scope["writers"] = writers
    scope["entries"] = [
        (e["function"], e["stage"], e["signature"], e["success"], e["reads"],
         [r["id"] for r in e["properties"]])
        for e in inv["entries"]
    ]
    by_method = {f"{row[0]} [{row[1]}]": identity([row, scope["dependencies"].get(row[0])])
                 for row in scope["entries"]}
    if len(by_method) != len(inv["entries"]):
        raise ValueError(f"{name} has duplicate proof entries")
    exports = [row for row in inv["entries"] if row["stage"] == "entry"]
    return {
        "exports": len(exports),
        "explicit_domains": sum(row["success"] == "explicit domain" for row in exports),
        "units": len(units),
        "bounded_reads": sum(row["reads"] == "bounded" for row in inv["entries"]),
        "properties": sum(len(e["properties"]) for e in inv["entries"]),
        "invariants": len(inv["invariants"]),
        "writers": len(writers),
        "obligations": sum(len(u["claims"]) + len(u["induction"]) for u in units),
        "cases": len(data["cases"]),
        "violation_queries": len(data["queries"]),
        "guarantees_sha256": identity(scope),
        "method_sha256": by_method,
    }, wasm


def inventory(root):
    results = {}
    for name in CONTRACTS:
        cpu, first = measure(root / "cpu", name)
        memory, second = measure(root / "memory", name)
        if cpu != memory:
            methods = sorted(k for k in cpu["method_sha256"].keys() | memory["method_sha256"].keys()
                             if cpu["method_sha256"].get(k) != memory["method_sha256"].get(k))
            detail = ", ".join(methods) or "contract scope or obligation counts"
            raise ValueError(f"{name} has different guarantees in the CPU and memory builds ({detail})")
        results[name] = dict(cpu, cpu_wasm_sha256=first, memory_wasm_sha256=second)
    link = json.loads((root / "linked" / "link.json").read_bytes())
    if link["status"] != "proved":
        raise ValueError("linked proof did not complete")
    results["linked"] = {
        "profile": link["profile"],
        "committed": [s["committed"] for s in link["steps"]],
        "obligations": sum(len(s["obligations"]) for s in link["steps"]),
        "guarantees_sha256": identity([link["scope"], link["steps"]]),
    }
    return results


def check(results, expected):
    def lines(value):
        return json.dumps(value, indent=2, sort_keys=True).splitlines(keepends=True)

    delta = "".join(difflib.unified_diff(lines(expected), lines(results), "reviewed", "candidate"))
    if delta:
        raise ValueError(f"Example proof changes need review.\n{delta}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="the complete output of verify_examples.py")
    parser.add_argument("--show", action="store_true", help="print the candidate inventory for review")
    args = parser.parse_args()
    try:
        results = inventory(args.directory)
        if args.show:
            print(json.dumps(results, indent=2, sort_keys=True))
        else:
            check(results, json.loads(BASELINE.read_bytes()))
            print("All ten modules and the linked example match the reviewed proof inventory.")
    except (OSError, ValueError, TypeError, KeyError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
