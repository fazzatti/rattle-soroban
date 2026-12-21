#!/usr/bin/env bash
# Cargo is the single source of the initial public version and future tags.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(awk -F'"' '/^\[package\]/{pkg=1;next} /^\[/{pkg=0}
    pkg && /^version[[:space:]]*=/ {print $2}' compiler/Cargo.toml)
number='(0|[1-9][0-9]*)'
if ! [[ $version =~ ^$number\.$number\.$number$ ]]; then
    echo 'Set a stable major.minor.patch version in compiler/Cargo.toml.' >&2
    exit 1
fi
printf 'v%s\n' "$version"
