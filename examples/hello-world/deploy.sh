#!/usr/bin/env bash
# This script creates a new contract on Stellar Testnet.
set -euo pipefail
cd -- "$(dirname -- "$0")"
[[ $# == 1 ]] || { echo "Usage: bash deploy.sh SOURCE" >&2; exit 2; }
source_key=$1
out=$(mktemp -d "${TMPDIR:-/tmp}/rattle-deploy.XXXXXXXX")
printf 'Verified build directory  %s\n' "$out" >&2
rattle-soroban build hello.rt --smt-dir "$out/proof" -o "$out/hello.wasm" >&2
id=$(stellar contract deploy --network testnet --source "$source_key" --optimize=false \
    --wasm "$out/hello.wasm")
[[ $id =~ ^C[A-Z2-7]{55}$ ]] || { echo "Invalid contract ID." >&2; exit 1; }
printf '%s\n' "$id"
