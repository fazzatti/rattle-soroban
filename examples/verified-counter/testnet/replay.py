#!/usr/bin/env python3
"""Compare the verified build with the deployment and replay the handwritten proof."""
from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from properties import prove

HERE = Path(__file__).resolve().parent


def check(actual, expected, label):
    if actual != expected:
        raise SystemExit(f"Mismatch for {label}. See the example README for the pinned toolchain.")


def replay(build, live):
    receipt = json.loads((HERE / "receipt.json").read_text())
    saved = (HERE / "counter.wasm").read_bytes()
    check(sha256(saved).hexdigest(), receipt["wasm_sha256"], "fixture digest")
    check(len(saved), receipt["bytes"], "fixture size")
    check(build.read_bytes(), saved, "inline-verified build")
    print("Verified build matches the saved deployment byte for byte.", flush=True)
    if live:
        with TemporaryDirectory() as directory:
            path = Path(directory) / "fetched.wasm"
            fetch = subprocess.run(["stellar", "contract", "fetch", "--network", "testnet",
                                    "--no-cache", "--id", receipt["contract"], "--out-file", path])
            if fetch.returncode:
                raise SystemExit("Testnet fetch failed. Use 'make replay' for the saved deployment.")
            check(path.read_bytes(), saved, "live Testnet module")
        print("Fresh Testnet fetch matches the build.")
    prove(saved, HERE.parent / "out/deployment-proof")


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path, help="Wasm compiled with --verify")
    parser.add_argument("--live", action="store_true", help="also fetch by Testnet contract ID")
    args = parser.parse_args()
    replay(args.build, args.live)
