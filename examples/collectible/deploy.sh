#!/usr/bin/env bash
# This script creates a new contract on Stellar Testnet.
set -euo pipefail
cd -- "$(dirname -- "$0")"
[[ $# == 1 ]] || { echo "Usage: bash deploy.sh SOURCE" >&2; exit 2; }
source_key=$1
owner=$(stellar keys public-key "$source_key")
out=$(mktemp -d "${TMPDIR:-/tmp}/rattle-deploy.XXXXXXXX")
printf 'Verified build directory  %s\n' "$out" >&2
rattle-soroban build collectible.rt --smt-dir "$out/proof" -o "$out/collectible.wasm" >&2
id=$(stellar contract deploy --network testnet --source "$source_key" --optimize=false \
    --wasm "$out/collectible.wasm" -- --uri "https://example.org/nft/" \
    --name Gallery --symbol ART --owner "$owner")
[[ $id =~ ^C[A-Z2-7]{55}$ ]] || { echo "Invalid contract ID." >&2; exit 1; }
printf '%s\n' "$id"
