"""Build the five proof examples and replay the actual saved queries locally."""

import argparse
from collections import Counter
from contextlib import contextmanager
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory


ROOT = Path(__file__).resolve().parents[2]
CLI = os.environ.get("RATTLE", ROOT / "target/debug/rattle-soroban")
REPLAY = ROOT / "compiler/tests/parity/resources/replay.py"
SOURCES = ("sep41/token", "vault/vault", "rwa/rwa", "rwa/policy", "collectible/collectible")


def replay(kind, folder, artifact):
    subprocess.run(
        [sys.executable, "-B", REPLAY, kind, folder, artifact, "--jobs", "1", "--timeout", "90"],
        check=True,
    )


@contextmanager
def destination(path):
    if path is None:
        with TemporaryDirectory(prefix="rattle-proofs-") as temporary:
            yield Path(temporary)
    else:
        path.mkdir(parents=True, mode=0o700)
        yield path


def build(root, goal, name):
    source = ROOT / f"examples/{name}.rt"
    proofs = root / goal / source.stem
    wasm = proofs.with_suffix(".wasm")
    flags = ["--profile", "sep41@0.5.2"] if name == "sep41/token" else []
    if goal == "memory":
        flags += ["--compare", root / "cpu" / source.stem / "receipt.json"]
    subprocess.run(
        [CLI, "build", source, "--optimize-for", goal, "--smt-dir", proofs, "-o", wasm, *flags],
        check=True,
    )
    subprocess.run([CLI, "verify", proofs / "spec.json", wasm], check=True)
    replay("--bundle", proofs, wasm)
    index = json.loads((proofs / "queries.json").read_bytes())
    inventory = json.loads((proofs / "receipt.json").read_bytes())["inventory"]
    open_units = [f"{row['function']} ({row['stage']})" for row in inventory["entries"]
                  if row["reads"] != "bounded"]
    if open_units:
        sys.exit(f"{name} has open storage reads in {', '.join(open_units)}")
    entries = [e for e in inventory["entries"] if e["stage"] == "entry"]
    units = list(index["units"].values())
    writers = {u["method"] for u in units if u["writes"] or u["renews"]}
    return Counter(
        exports=len(entries),
        explicit_domains=sum(e["success"] == "explicit domain" for e in entries),
        units=len(units),
        properties=sum(len(row["properties"]) for row in inventory["entries"]),
        bounded_read_sets=len(inventory["entries"]),
        invariants=len(inventory["invariants"]),
        writers=len(writers),
        obligations=sum(u["obligations"] + len(u["induction"]) for u in units),
        unsat_queries=len(index["queries"]),
        sat_queries=len(index["cases"]),
    )


def verify(root):
    totals = {}
    for goal in ["cpu", "memory"]:
        totals[goal] = sum((build(root, goal, name) for name in SOURCES), Counter())
        if totals[goal]["exports"] != 121:
            sys.exit(f"Check the example export inventory for {goal}")
    manifest = ROOT / "examples/regulated-vault.toml"
    linked = root / "linked"
    subprocess.run([CLI, "verify-linked", manifest, "--smt-dir", linked], check=True)
    replay("--linked", linked, manifest)
    steps = json.loads((linked / "link.json").read_bytes())["steps"]
    for goal, counts in totals.items():
        print(goal, "·", " · ".join(f"{n} {k}" for k, n in counts.items()))
    print(len(steps), "linked transitions ·", sum(len(s["obligations"]) for s in steps), "checks")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, help="keep all evidence in a new directory")
    with destination(parser.parse_args().out) as folder:
        verify(folder)
