"""Collect the license files shipped in the pinned compiler dependencies."""
import json
from pathlib import Path
import shutil
from subprocess import check_output
import sys


def collect(destination):
    destination.mkdir()
    graph = json.loads(check_output([
        "cargo", "metadata", "--locked", "--offline", "--format-version=1",
    ]))
    for package in graph["packages"]:
        if not package["source"]:
            continue
        source = Path(package["manifest_path"]).parent
        name = package["name"] + "-" + package["version"]
        output = destination / name
        output.mkdir()
        for file in source.iterdir():
            if file.is_file() and file.name.lower().startswith((
                "license", "licence", "copying", "copyright", "notice"
            )):
                shutil.copyfile(file, output / file.name)
        # Some workspaces include the license only in their upstream root.
        # These packages all explicitly allow the Apache 2.0 option.
        if not any(output.iterdir()):
            if "Apache-2.0" not in (package["license"] or ""):
                raise ValueError(f"Manually review the license for {name}")
            shutil.copyfile("compiler/src/soroban/stdlib/LICENSE", output / "Apache-2.0")
        record = [name, package["license"], package["repository"]]
        (output / "origin.txt").write_text("\n".join(filter(None, record)) + "\n")


if __name__ == "__main__":
    collect(Path(sys.argv[1]))
