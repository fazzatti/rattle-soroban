"""Bind a Marketplace upload to the editor package tested on main."""

import hashlib
import json
import os
from pathlib import Path
import sys
import xml.etree.ElementTree as ET
from zipfile import ZipFile


def tested_run(runs, sha):
    for run in runs:
        if (
            run["event"] == "push"
            and run["head_branch"] == "main"
            and run["head_sha"] == sha
            and run["conclusion"] == "success"
            and run["head_repository"]["full_name"] == "fazzatti/rattle-soroban"
            and run["path"] == ".github/workflows/release.yml"
            and isinstance(run["id"], int)
        ):
            return run["id"]
    raise SystemExit("No successful Verify and release push run for this main commit.")


def check_package(path, version):
    with ZipFile(path) as package:
        manifest = json.loads(package.read("extension/package.json"))
        vsix = ET.fromstring(package.read("extension.vsixmanifest"))
    identity = vsix.find("{*}Metadata/{*}Identity")
    expected = ("fazzatti", "rattle-soroban", version)
    if (manifest["publisher"], manifest["name"], manifest["version"]) != expected:
        raise SystemExit("Unexpected extension ID or version in package.json.")
    if identity is None or tuple(identity.get(k) for k in ("Publisher", "Id", "Version")) != expected:
        raise SystemExit("Unexpected extension ID or version in the VSIX manifest.")


if __name__ == "__main__":
    command, value = sys.argv[1:]
    version = json.loads(Path("editor/package.json").read_text())["version"]
    if command == "run":
        if value != version:
            raise SystemExit(f"Expected extension version {version}.")
        run_id = tested_run(json.load(sys.stdin)["workflow_runs"], os.environ["GITHUB_SHA"])
        print(f"run_id={run_id}")
    elif command == "check":
        path = Path(value)
        check_package(path, version)
        print(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path}")
    else:
        raise SystemExit("Expected run or check.")
