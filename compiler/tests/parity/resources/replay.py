"""Replay trusted, locally compiled typed Soroban obligations with the Z3 CLI.

This checks the stored counterexample queries. Use rattle-soroban verify
with spec.json and the module to reconstruct them and check reachability.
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


def bundle(folder, wasm):
    binary = wasm.read_bytes()
    digest = sha(binary)
    methods = exports(binary)
    index = json.loads((folder / "queries.json").read_bytes(), object_pairs_hook=unique)
    check(type(index["format"]) is int and index["format"] == 1, f"{folder}: unknown index format")
    check(index["wasm_sha256"] == digest, f"{wasm}: wrong module")
    check(index["spec_sha256"] == sha((folder / "spec.json").read_bytes()), f"{folder}: wrong spec")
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
        statements = re.sub(r";[^\n]*", "", body).strip()
        check("(assert" in statements and statements.count("(check-sat)") == 1
              and statements.endswith("(check-sat)"), f"{path}: incomplete query")
        jobs.append((path, expected[name]))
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
    try:
        result = subprocess.run(["z3", "-in", "-smt2", f"-T:{timeout}"], input=content,
                                capture_output=True, timeout=timeout + 5, check=False)
    except subprocess.TimeoutExpired:
        return "timeout"
    if result.returncode or result.stderr or result.stdout.strip() != b"unsat":
        return f"exit {result.returncode}, output {(result.stdout + result.stderr)[:256]!r}"
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", nargs=2, type=Path, metavar=("DIRECTORY", "WASM"),
                        help="replay one typed build instead of all five suites")
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--timeout", type=int, default=60, help="seconds per obligation")
    options = parser.parse_args()
    if options.jobs < 1 or options.timeout < 1:
        parser.error("jobs and timeout must be positive")
    if options.bundle:
        jobs = bundle(*options.bundle)
    else:
        jobs = workspace(Path(os.environ.get("RATTLE", "target/debug/rattle-soroban")))
    print(subprocess.check_output(["z3", "--version"], text=True).strip(), flush=True)
    failures = 0
    with ThreadPoolExecutor(max_workers=options.jobs) as workers:
        results = workers.map(lambda job: replay(job, options.timeout), jobs)
        for (path, digest), error in zip(jobs, results):
            failures += error is not None
            print("FAILED" if error else "ok", path, digest, error or "UNSAT")
    print(f"queries {len(jobs)} failed {failures} UNSAT {len(jobs) - failures}")
    return int(bool(failures))


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError, KeyError, TypeError, AttributeError, subprocess.CalledProcessError) as err:
        sys.exit(f"Cannot replay proofs: {err}")
