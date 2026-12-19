#!/usr/bin/env python3
"""Rebuild, compare the exact Testnet fixture and prove it. Never signs."""
from argparse import ArgumentParser
from hashlib import sha256
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from counter import prove

ROOT = Path(__file__).resolve().parents[1]


def check(actual, expected, label):
    if actual != expected:
        raise SystemExit(f"Mismatch for {label}. See README for the pinned toolchain.")


def replay(live):
    receipt = json.loads((ROOT / "testnet/receipt.json").read_text())
    source = ROOT / "examples/counter.rt"
    saved = (ROOT / "testnet/counter.wasm").read_bytes()
    check(sha256(source.read_bytes()).hexdigest(), receipt["source_sha256"], "source digest")
    check(sha256(saved).hexdigest(), receipt["wasm_sha256"], "fixture digest")
    check(len(saved), receipt["bytes"], "fixture size")
    with TemporaryDirectory() as directory:
        built = Path(directory) / "rebuilt.wasm"
        subprocess.run(["cargo", "run", "--locked", "--", "build", source, "-o", built],
                       cwd=ROOT, check=True)
        check(built.read_bytes(), saved, "recompiled contract")
        print("Build matches the saved deployment byte for byte.", flush=True)
        annotated = Path(directory) / "annotated.wasm"
        subprocess.run(["cargo", "run", "--locked", "--", "build",
                        ROOT / "examples/counter_spec.rt", "--verify", "-o", annotated,
                        "--smt-dir", ROOT / "out/counter-spec-proof"],
                       cwd=ROOT, check=True, env={**os.environ, "RATTLE_PYTHON": sys.executable})
        check(annotated.read_bytes(), saved, "inline-verified contract")
        print("Inline-verified build also matches the deployment byte for byte.", flush=True)
        if live:
            downloaded = Path(directory) / "fetched.wasm"
            subprocess.run(["stellar", "contract", "fetch", "--network", "testnet",
                            "--no-cache", "--id", receipt["contract"], "--out-file", downloaded],
                           cwd=ROOT, check=True)
            saved = downloaded.read_bytes()
            check(sha256(saved).hexdigest(), receipt["wasm_sha256"], "Testnet hash")
            check(saved, built.read_bytes(), "Testnet contract")
            print("Fresh Testnet fetch matches the build.")
        prove(saved, ROOT / "out/proof")


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--live", action="store_true", help="also fetch and compare the live Wasm")
    replay(parser.parse_args().live)
