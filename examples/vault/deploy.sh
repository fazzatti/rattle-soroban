#!/usr/bin/env bash
# This script creates a new contract on Stellar Testnet.
set -euo pipefail
cd -- "$(dirname -- "$0")"
[[ $# == 1 || $# == 2 ]] || { echo "Usage: bash deploy.sh SOURCE [ASSET_ID]" >&2; exit 2; }
source_key=$1
asset=${2:-}
if [[ -z $asset ]]; then
    asset=$(stellar contract id asset --network testnet --asset native)
fi
[[ $asset =~ ^C[A-Z2-7]{55}$ ]] || { echo "Expected an asset contract ID." >&2; exit 1; }
out=$(mktemp -d "${TMPDIR:-/tmp}/rattle-deploy.XXXXXXXX")
printf 'Verified build directory  %s\n' "$out" >&2
rattle-soroban build vault.rt --smt-dir "$out/proof" -o "$out/vault.wasm" >&2
id=$(stellar contract deploy --network testnet --source "$source_key" --optimize=false \
    --wasm "$out/vault.wasm" -- --name "Testnet Vault Share" \
    --symbol TVS --asset "$asset" --decimals_offset 0)
[[ $id =~ ^C[A-Z2-7]{55}$ ]] || { echo "Invalid contract ID." >&2; exit 1; }
printf '%s\n' "$id"
