"""Record the SDK reference build without storing command paths or flag values."""

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

from observations import check, sha


FILE = "build.json"
HOST = Path("compiler/tests/host/Cargo.toml")
OPTIONS = ["--locked", "--optimize=true"]
VERSION = r"[0-9]+\.[0-9]+\.[0-9]+(?:-(?:nightly|beta|rc)(?:\.[0-9]+)?)?"
OVERRIDES = {
    "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS",
    "CARGO_TARGET_WASM32V1_NONE_RUSTFLAGS", "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTC", "CARGO_BUILD_RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
    "CARGO_TARGET_WASM32V1_NONE_LINKER",
} | {f"CARGO_PROFILE_RELEASE_{key}" for key in (
    "OPT_LEVEL", "OVERFLOW_CHECKS", "CODEGEN_UNITS", "LTO", "DEBUG", "STRIP", "PANIC",
    "DEBUG_ASSERTIONS", "INCREMENTAL",
)}


def version(command):
    # Version banners can include paths or wrapper diagnostics. Keep only
    # the version token. The built Wasm and Rattle CLI have their own hashes.
    proc = subprocess.run([command, "--version"], capture_output=True, check=False)
    first = proc.stdout.split(b"\n", 1)[0].split()
    check(proc.returncode == 0 and len(first) >= 2, "missing tool version")
    return first[1].decode("ascii")


def inputs(manifest, host=False):
    # The generated integer, conversion and Stellar workspaces have
    # resolved their local members before the first --locked build.
    root = manifest.parent
    lock = (root / "Cargo.lock").read_bytes()
    patterns = ("guest/*/Cargo.toml", "support/*/Cargo.toml") if host else ("*/Cargo.toml",)
    members = {p.relative_to(root).as_posix(): sha(p.read_bytes())
               for pattern in patterns for p in root.glob(pattern)}
    members["Cargo.toml"] = sha(manifest.read_bytes())
    return {"manifests_sha256": sha(json.dumps(members, sort_keys=True).encode()),
            "lock_sha256": sha(lock)}


def settings(guest, host):
    return {
        "host": inputs(host, host=True),
        "guest": inputs(guest),
        "overrides": {key: sha(os.environ[key].encode()) for key in OVERRIDES if key in os.environ},
    }


def validate(data):
    def digest(value):
        return isinstance(value, str) and re.fullmatch("[0-9a-f]{64}", value)

    keys = {"rustc", "cargo", "stellar", "target", "profile", "options", "overrides",
            "guest", "host"}
    check(isinstance(data, dict) and data.keys() == keys, "unexpected reference build fields")
    for tool in ("rustc", "cargo", "stellar"):
        check(isinstance(data[tool], str) and re.fullmatch(VERSION, data[tool]),
              f"invalid {tool} version")
    check(data["target"] == "wasm32v1-none" and data["profile"] == "release"
          and data["options"] == OPTIONS, "unexpected reference build options")
    flags = data["overrides"]
    check(isinstance(flags, dict) and flags.keys() <= OVERRIDES and all(map(digest, flags.values())),
          "invalid reference build overrides")
    for kind in ("guest", "host"):
        files = data[kind]
        check(isinstance(files, dict) and files.keys() == {"manifests_sha256", "lock_sha256"}
              and all(map(digest, files.values())), f"invalid {kind} build inputs")
    return data


def read(path):
    return validate(json.loads(path.read_bytes()))


def consistent(builds, required=False):
    """Different suites use distinct guests, but one host, compiler and CLI."""
    if not required and not any(builds.values()):
        return None
    common = None
    for name, data in builds.items():
        check(data is not None, f"{name}: missing reference build metadata")
        shared = {key: value for key, value in data.items() if key != "guest"}
        check(common is None or common == shared, f"{name}: mixed reference builds")
        common = shared
    if "parity" in builds and "migration" in builds:
        check(builds["parity"] == builds["migration"], "migration: different reference workspace")
    return common


def start(path, guest, stellar="", host=HOST):
    rustc = os.environ.get("RUSTC") or os.environ.get("CARGO_BUILD_RUSTC") or "rustc"
    data = validate(dict(
        rustc=version(rustc), cargo=version("cargo"), stellar=stellar or version("stellar"),
        target="wasm32v1-none", profile="release", options=OPTIONS, **settings(guest, host),
    ))
    with path.open("x") as stream:
        stream.write(json.dumps(data, indent=2, sort_keys=True) + "\n")
    return data["stellar"]


def finish(path, guest, host=HOST):
    data = read(path)
    for key, current in settings(guest, host).items():
        check(data[key] == current, f"reference build {key} changed during comparison")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("start", "finish"))
    parser.add_argument("output", type=Path)
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--stellar-version", default="")
    args = parser.parse_args()
    try:
        path = args.output / FILE
        if args.mode == "start":
            print(start(path, args.manifest, args.stellar_version))
        else:
            finish(path, args.manifest)
    except (OSError, ValueError) as exc:
        sys.exit(f"Reference build metadata failed. {exc}")
