"""Replay trusted, locally compiled typed Soroban obligations with the Z3 CLI.

Check both UNSAT violation queries and SAT feasibility cases. Use
rattle-soroban verify with spec.json and the module to reconstruct the
required units, guards and case list independently of this file set.
"""
import argparse
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from observations import SUITES, check, leb, modules, sha


# The migrated ports have no proof annotations. Pace uses one verified
# module for both algorithms. Each of these five suites has typed queries.
COUNTS = {"parity": 108, "stellar": 40, "integers": 12, "conversions": 18, "pace": 1}


def exports(data):
    """Read only public function names, independently of the proof index."""
    check(data[:8] == b"\0asm\x01\0\0\0", "expected a Wasm 1 module")
    pos = 8
    names = set()
    found = False
    while pos < len(data):
        tag = data[pos]
        size, start = leb(data, pos + 1)
        pos = start + size
        check(pos <= len(data), "truncated Wasm section")
        if tag != 7:
            continue
        check(not found, "duplicate export section")
        found = True
        count, at = leb(data, start)
        for _ in range(count):
            length, at = leb(data, at)
            check(at + length < pos, "truncated export")
            name = data[at:at + length].decode("utf-8")
            kind = data[at + length]
            _, at = leb(data, at + length + 1)
            if kind == 0:
                check(name not in names, f"duplicate function {name}")
                names.add(name)
        check(at == pos, "invalid export section")
    check(names, "module has no exported functions")
    return names


def unique(pairs):
    values = dict(pairs)
    check(len(values) == len(pairs), "duplicate proof index key")
    return values


def role(name, methods):
    parts = Path(name).parts
    stem = Path(name).stem
    if len(parts) == 1:
        check(stem.removesuffix(".context").removesuffix(".item") in methods
              and stem.count(".") <= 1, f"unrecognized obligation {name}")
        return stem
    check(len(parts) == 3 and parts[0] == "induction" and parts[1] in methods,
          f"unrecognized induction obligation {name}")
    return f"{parts[1]} induction {stem}"


def require_query(body, path):
    statements = re.sub(r";[^\n]*", "", body).strip()
    check("(assert" in statements and statements.count("(check-sat)") == 1
          and statements.endswith("(check-sat)"), f"{path}: incomplete query")


def read_case(content, path):
    case = json.loads(content, object_pairs_hook=unique)
    check(case["expect"] == "sat" and isinstance(case["label"], str) and case["label"]
          and isinstance(case["arguments"], dict) and isinstance(case["query"], str),
          f"{path}: invalid witness")
    return case["query"]


def review(folder, index, methods, query_digest):
    """Match a two-stage index against its model and completed receipt."""
    path = folder / "receipt.json"
    model = index.get("model_sha256")
    if model is None:
        # Wasm-only and pre-review bundles can be replayed on their own.
        check("model_sha256" not in index or not path.exists(), f"{folder}: stale receipt")
        return
    check(path.is_file() and (folder / "model.rt").is_file(), f"{folder}: incomplete review")
    receipt = json.loads(path.read_bytes(), object_pairs_hook=unique)
    inventory = receipt["inventory"]
    specs = json.loads((folder / "spec.json").read_bytes(), object_pairs_hook=unique)
    check(receipt["status"] == "proved"
          and receipt["stages"] == ["source projection", "lifted Wasm"]
          and receipt["queries_sha256"] == query_digest
          and inventory["model_sha256"] == model == sha((folder / "model.rt").read_bytes())
          and inventory["wasm_sha256"] == index["wasm_sha256"]
          and inventory["profile"] == index["profile"]
          and len(specs) == 1 and inventory["source_sha256"] == sha(specs[0]["typed"].encode())
          and inventory["optimization"] == specs[0].get("optimization", "cpu"),
          f"{folder}: changed or incomplete review")
    entries = [row["function"] for row in inventory["entries"] if row["stage"] == "entry"]
    check(len(entries) == len(methods) and set(entries) == methods,
          f"{folder}: review scope differs from Wasm exports")
    for name, row in index["units"].items():
        check(len(row["claims"]) == row["obligations"]
              and all(c["origin"] and c["violation"] for c in row["claims"]),
              f"{folder}: incomplete claims for {name}")


def bundle(folder, wasm):
    binary = wasm.read_bytes()
    digest = sha(binary)
    methods = exports(binary)
    data = (folder / "queries.json").read_bytes()
    index = json.loads(data, object_pairs_hook=unique)
    check(type(index["format"]) is int and index["format"] == 1, f"{folder}: unknown index format")
    check(index["wasm_sha256"] == digest, f"{wasm}: wrong module")
    check(index["spec_sha256"] == sha((folder / "spec.json").read_bytes()), f"{folder}: wrong spec")
    review(folder, index, methods, sha(data))
    expected = index["queries"]
    actual = {p.relative_to(folder).as_posix(): p for p in folder.rglob("*.smt2")}
    check(expected.keys() == actual.keys(), f"{folder}: missing or extra query")
    check(all(f"{name}.smt2" in actual for name in methods), f"{folder}: missing entry query")
    jobs = []
    for name, path in sorted(actual.items()):
        label = role(name, methods)
        content = path.read_bytes()
        check(expected[name] == sha(content), f"{path}: changed query")
        body = content.decode("utf-8")
        check(body.startswith(f"; {label} counterexample, wasm sha256 {digest}\n"),
              f"{path}: wrong obligation or Wasm header")
        require_query(body, path)
        jobs.append((path, expected[name]))

    # Older bundles have no feasibility cases. For a current bundle every
    # case belongs to a real entry, policy context or iteration obligation.
    cases = index.get("cases", {})
    labels = {}
    if "units" in index:
        units = index["units"]
        required = {name.removesuffix(".smt2") for name in actual if "/" not in name}
        check(units.keys() == required, f"{folder}: missing or extra proof unit")
        induction = set()
        for unit, row in units.items():
            check(row["method"] == unit.split(".")[0] and row["cases"][-1:] == ["modeled success"],
                  f"{folder}: missing successful execution for {unit}")
            for number, label in enumerate(row["cases"]):
                labels[f"cases/{unit}.{number}.json"] = label
            for law in row["induction"]:
                induction.add(f"induction/{row['method']}/{law}.smt2")
        check(induction == {name for name in expected if "/" in name}, f"{folder}: missing induction")
        check(labels.keys() == cases.keys(), f"{folder}: missing required case")
    files = {p.relative_to(folder).as_posix(): p for p in (folder / "cases").rglob("*.json")}
    check(cases.keys() == files.keys(), f"{folder}: missing or extra witness")
    for name, path in sorted(files.items()):
        unit, _, number = path.stem.rpartition(".")
        check(name == f"cases/{unit}.{number}.json" and f"{unit}.smt2" in expected
              and re.fullmatch(r"0|[1-9][0-9]*", number)
              and (number == "0" or f"cases/{unit}.{int(number)-1}.json" in cases),
              f"{path}: wrong witness unit or index")
        data = path.read_bytes()
        check(cases[name] == sha(data), f"{path}: changed witness")
        body = read_case(data, path)
        if labels:
            check(json.loads(data)["label"] == labels[name], f"{path}: wrong case label")
        check(body.startswith(f"; {unit} witness, wasm sha256 {digest}\n"),
              f"{path}: wrong witness header")
        require_query(body, path)
        jobs.append((path, cases[name]))
    return jobs


def linked(folder, manifest):
    """Recheck each role against its pinned source, then every transaction."""
    import tomllib
    content = manifest.read_bytes()
    digest = sha(content)
    pins = tomllib.loads(content.decode())
    index = json.loads((folder / "link.json").read_bytes(), object_pairs_hook=unique)
    check(index["profile"] == pins["profile"] == "regulated-vault@1"
          and index["protocol"] == pins["protocol"] == 30
          and index["format"] == 1 and index["status"] == "proved"
          and index["manifest_sha256"] == digest, "wrong linked manifest")
    jobs = []
    for role in ("vault", "asset", "policy"):
        root, wasm = folder / role, folder / f"{role}.wasm"
        pin = pins[role]
        source = (manifest.parent / pin["source"]).resolve()
        check(source.is_relative_to(manifest.parent.resolve()), f"{role}: non-local source")
        data = (root / "receipt.json").read_bytes()
        receipt = json.loads(data, object_pairs_hook=unique)
        inventory = receipt["inventory"]
        check(sha(data) == index["receipts"][role] and receipt["status"] == "proved"
              and receipt["stages"] == ["source projection", "lifted Wasm"]
              and sha(source.read_bytes()) == inventory["source_sha256"] == pin["source_sha256"]
              and sha(wasm.read_bytes()) == inventory["wasm_sha256"] == pin["wasm_sha256"]
              and sha((root / "model.rt").read_bytes()) == inventory["model_sha256"]
              and sha((root / "queries.json").read_bytes()) == receipt["queries_sha256"],
              f"{role}: incomplete or changed linked role")
        jobs.extend(bundle(root, wasm))
    expected = index["files"]
    check(len(index["steps"]) == 9 and len(expected) == 27, "incomplete linked execution")
    actual = {p.relative_to(folder).as_posix() for p in (folder / "transitions").rglob("*") if p.is_file()}
    check(actual == expected.keys(), "unexpected linked query set")
    for i, step in enumerate(index["steps"], start=1):
        name = f"step-{i:02}"
        check(step["id"] == name and step["committed"] is (i not in (1, 5, 7))
              and step["obligations"], f"{name}: wrong transaction outcome")
        for amount in (None, 1, 20_000_000):
            suffix = f"-{amount}.json" if amount else ".smt2"
            key = f"transitions/{name}{suffix}"
            file = folder / key
            data = file.read_bytes()
            check(sha(data) == expected[key], f"{file}: changed linked query")
            if amount:
                case = json.loads(data, object_pairs_hook=unique)
                check(case["label"] == step["label"] and case["arguments"] == {"redemption": str(amount)},
                      f"{file}: wrong endpoint")
                body, goal = read_case(data, file), "witness"
            else:
                body, goal = data.decode(), "counterexample"
            check(body.startswith(f"; {name} {goal}, manifest sha256 {digest}\n"),
                  f"{file}: invalid linked header")
            require_query(body, file)
            jobs.append((file, expected[key]))
    return jobs


def workspace(compiler):
    identity = sha(compiler.read_bytes())
    print(f"Compiler SHA-256 {identity}")
    jobs = []
    for suite, n in COUNTS.items():
        base = Path(SUITES[suite])
        check((base / "compiler.sha256").read_text().strip() == identity,
              f"{base}: results belong to a different compiler")
        data = modules(suite, base)
        if suite == "pace":
            pairs = [(base / "proof", base / "pace.wasm")]
        else:
            pairs = []
            for guest in data.values():
                wasm = base / guest["rattle"]["file"]
                key = wasm.stem.removeprefix("int_") if suite == "integers" else wasm.stem
                pairs.append((base / "proofs" / key, wasm))
            folders = {p.parent for p in (base / "proofs").rglob("queries.json")}
            check(folders == {folder for folder, _ in pairs}, f"{suite}: unexpected proof set")
        check(len(pairs) == n, f"{suite}: expected {n} verified modules")
        before = len(jobs)
        for folder, wasm in pairs:
            check((folder / "model.rt").read_bytes().strip(), f"{folder}: missing source model")
            jobs.extend(bundle(folder, wasm))
        print(f"{suite}  {n} modules  {len(jobs) - before} queries")
    return jobs


def replay(job, timeout):
    path, digest = job
    content = path.read_bytes()
    check(sha(content) == digest, f"{path}: changed after indexing")
    witness = path.suffix == ".json"
    if witness:
        content = read_case(content, path).encode()
    expected = b"sat" if witness else b"unsat"
    try:
        result = subprocess.run(["z3", "-in", "-smt2", f"-T:{timeout}"], input=content,
                                capture_output=True, timeout=timeout + 5, check=False)
    except subprocess.TimeoutExpired:
        return "timeout"
    if result.returncode or result.stderr or result.stdout.strip() != expected:
        return f"exit {result.returncode}, output {(result.stdout + result.stderr)[:256]!r}"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--linked", nargs=2, type=Path, metavar=("DIRECTORY", "MANIFEST"),
                       help="replay a linked scenario and all three role bundles (Python 3.11+)")
    group.add_argument("--bundle", nargs=2, type=Path, metavar=("DIRECTORY", "WASM"),
                        help="replay one typed build instead of all five suites")
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--timeout", type=int, default=60, help="seconds per obligation")
    options = parser.parse_args()
    if options.jobs < 1 or options.timeout < 1:
        parser.error("jobs and timeout must be positive")
    if options.bundle:
        jobs = bundle(*options.bundle)
    elif options.linked:
        jobs = linked(*options.linked)
    else:
        jobs = workspace(Path(os.environ.get("RATTLE", "target/debug/rattle-soroban")))
    print(subprocess.check_output(["z3", "--version"], text=True).strip(), flush=True)
    failures = 0
    totals = {"SAT": 0, "UNSAT": 0}
    with ThreadPoolExecutor(max_workers=options.jobs) as workers:
        results = workers.map(lambda job: replay(job, options.timeout), jobs)
        for (path, digest), error in zip(jobs, results):
            failures += error is not None
            expected = "SAT" if path.suffix == ".json" else "UNSAT"
            totals[expected] += error is None
            print("FAILED" if error else "ok", path, digest, error or expected)
    print(f"queries {len(jobs)} failed {failures} UNSAT {totals['UNSAT']} SAT {totals['SAT']}")
    return int(bool(failures))


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError, KeyError, TypeError, AttributeError, subprocess.CalledProcessError) as err:
        sys.exit(f"Cannot replay proofs: {err}")
