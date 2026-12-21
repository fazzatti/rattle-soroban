"""Bind a Marketplace upload to the editor package tested on main."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import sys
import xml.etree.ElementTree as ET
from zipfile import BadZipFile, ZipFile


EDITOR = Path(__file__).resolve().parents[1] / "editor"
PACKAGED_NAMES = {"README.md": "readme.md", "CHANGELOG.md": "changelog.md", "LICENSE": "LICENSE.txt"}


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


def check_manifests(manifest, vsix, source):
    expected = ("fazzatti", "rattle-soroban", source["version"])
    if tuple(manifest.get(k) for k in ("publisher", "name", "version")) != expected:
        raise SystemExit("Unexpected extension ID or version in package.json.")
    identities = vsix.findall("{*}Metadata/{*}Identity")
    if len(identities) != 1 or tuple(identities[0].get(k) for k in ("Publisher", "Id", "Version")) != expected:
        raise SystemExit("Unexpected extension ID or version in the VSIX manifest.")

    runtime = {key: value for key, value in source.items()
               if key not in {"scripts", "devDependencies", "files", "overrides"}}
    runtime["license"] = "SEE LICENSE IN LICENSE.txt"
    if manifest != runtime:
        raise SystemExit("Installed package.json differs from the runtime manifest.")

    metadata = vsix.find("{*}Metadata")
    for field, value in {
        "DisplayName": manifest["displayName"],
        "Description": manifest["description"],
        "Categories": ",".join(manifest["categories"]),
        "License": "extension/LICENSE.txt",
        "Icon": "extension/" + manifest["icon"],
    }.items():
        if metadata.findtext("{*}" + field) != value:
            raise SystemExit(f"Unexpected VSIX {field}.")

    tags = metadata.findtext("{*}Tags", "").split(",")
    if len(manifest["keywords"]) > 30 or not set(manifest["keywords"]).issubset(tags):
        raise SystemExit("Unexpected VSIX keywords.")
    properties = {prop.get("Id"): prop.get("Value") for prop in metadata.findall("{*}Properties/{*}Property")}
    if properties.get("Microsoft.VisualStudio.Code.Engine") != manifest["engines"]["vscode"]:
        raise SystemExit("Unexpected VS Code engine.")
    for field, url in {
        "Source": manifest["repository"]["url"],
        "Support": manifest["bugs"]["url"],
        "Learn": manifest["homepage"],
    }.items():
        if properties.get("Microsoft.VisualStudio.Services.Links." + field) != url:
            raise SystemExit(f"Unexpected VSIX {field} link.")

    assets = vsix.findall("{*}Assets/{*}Asset")
    expected_assets = {
        "Microsoft.VisualStudio.Code.Manifest": "extension/package.json",
        "Microsoft.VisualStudio.Services.Content.Details": "extension/readme.md",
        "Microsoft.VisualStudio.Services.Content.Changelog": "extension/changelog.md",
        "Microsoft.VisualStudio.Services.Content.License": "extension/LICENSE.txt",
        "Microsoft.VisualStudio.Services.Icons.Default": "extension/" + manifest["icon"],
    }
    if len(assets) != len(expected_assets) or {a.get("Type"): a.get("Path") for a in assets} != expected_assets:
        raise SystemExit("Unexpected VSIX gallery assets.")


def check_package(path, *, approved_sha256=None, editor=EDITOR):
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    if approved_sha256 is not None and approved_sha256 != digest:
        raise SystemExit(f"VSIX SHA-256 does not match the approved artifact. Downloaded {digest}.")

    source = json.loads((editor / "package.json").read_text())
    payload = {"extension/" + PACKAGED_NAMES.get(f, f): f for f in source["files"]}
    expected = set(payload) | {"extension.vsixmanifest", "[Content_Types].xml", "extension/package.json"}
    with ZipFile(path) as package:
        if len(package.namelist()) != len(expected) or set(package.namelist()) != expected:
            raise SystemExit("VSIX has missing, duplicate or unexpected files.")
        for entry in package.infolist():
            mode = entry.external_attr >> 16
            if mode & 0o111 or stat.S_IFMT(mode) not in (0, stat.S_IFREG):
                raise SystemExit(f"Unexpected executable or special file in VSIX: {entry.filename}")
        manifest = json.loads(package.read("extension/package.json"))
        vsix = ET.fromstring(package.read("extension.vsixmanifest"))
        check_manifests(manifest, vsix, source)
        for asset in vsix.findall("{*}Assets/{*}Asset"):
            if asset.get("Path") not in expected:
                raise SystemExit("VSIX manifest references a missing asset.")
        ET.fromstring(package.read("[Content_Types].xml"))
        for name, original in payload.items():
            data = package.read(name)
            # The main build compares generated bytes before the host test.
            # The publish job has a clean checkout and the approved VSIX hash.
            if approved_sha256 is not None and original.startswith("dist/"):
                continue
            if data != (editor / original).read_bytes():
                raise SystemExit(f"VSIX differs from the build: {name}")
    return digest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("run").add_argument("version")
    commands.add_parser("check").add_argument("path", type=Path)
    approved = commands.add_parser("approved")
    approved.add_argument("path", type=Path)
    approved.add_argument("sha256")
    args = parser.parse_args()
    if args.command == "run":
        version = json.loads((EDITOR / "package.json").read_text())["version"]
        if args.version != version:
            raise SystemExit(f"Expected extension version {version}.")
        run_id = tested_run(json.load(sys.stdin)["workflow_runs"], os.environ["GITHUB_SHA"])
        print(f"run_id={run_id}")
    else:
        try:
            digest = check_package(args.path, approved_sha256=args.sha256 if args.command == "approved" else None)
        except (BadZipFile, ET.ParseError, ValueError, KeyError, OSError) as error:
            raise SystemExit(f"Invalid VSIX or missing build input: {error}") from error
        print(f"{digest}  {args.path}")
