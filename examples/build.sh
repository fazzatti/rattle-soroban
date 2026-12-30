#!/usr/bin/env bash
# A failed rebuild must leave the last example module and bundle together.
set -euo pipefail
name=$1
proof=$2
verbose=$3
shift 3
set -- "$@" build "$name.rt"
if [[ "$verbose" == 1 ]]; then set -- "$@" --verbose; fi
mkdir -p out
if [[ ! -e "$proof" && ! -L "$proof" ]]; then
    exec "$@" -o "out/$name.wasm" --smt-dir "$proof"
fi
if [[ ! -d "$proof" || -L "$proof" || ! -f "$proof/spec.json" ]]; then
    echo "Inspect $proof before rebuilding. Expected a previous example bundle." >&2
    exit 1
fi
run=$(mktemp -d "out/$name-build.XXXXXXXX")
"$@" -o "$run/new.wasm" --smt-dir "$run/new"
mv "$proof" "$run/proof"
if [[ -f "out/$name.wasm" ]]; then mv "out/$name.wasm" "$run/$name.wasm"; fi
mv "$run/new" "$proof"
mv "$run/new.wasm" "out/$name.wasm"
echo "Current proof at $proof. Previous build saved in $run."
