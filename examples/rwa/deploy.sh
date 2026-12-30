#!/usr/bin/env bash
# This script creates a new contract on Stellar Testnet.
set -euo pipefail
cd -- "$(dirname -- "$0")"
[[ $# == 2 ]] || { echo "Usage: bash deploy.sh SOURCE ISSUER" >&2; exit 2; }
source_key=$1
owner=$(stellar keys public-key "$source_key")
issuer=$(stellar keys public-key "$2")
[[ $issuer != "$owner" ]] || { echo "Use distinct admin and issuer identities." >&2; exit 1; }
out=$(mktemp -d "${TMPDIR:-/tmp}/rattle-deploy.XXXXXXXX")
printf 'Verified build directory  %s\n' "$out" >&2
rattle-soroban build policy.rt --smt-dir "$out/policy" -o "$out/policy.wasm" >&2
rattle-soroban build rwa.rt --smt-dir "$out/proof" -o "$out/rwa.wasm" >&2
policy=$(stellar contract deploy --network testnet --source "$source_key" --optimize=false \
    --wasm "$out/policy.wasm" -- --admin "$owner" --issuer "$issuer")
[[ $policy =~ ^C[A-Z2-7]{55}$ ]] || { echo "Invalid policy ID." >&2; exit 1; }
printf 'Policy  %s\n' "$policy" >&2
id=$(stellar contract deploy --network testnet --source "$source_key" --optimize=false \
    --wasm "$out/rwa.wasm" -- --name "Testnet Participation Unit" \
    --symbol TPU --admin "$owner" --manager "$issuer" \
    --compliance "$policy" --identity_verifier "$policy")
[[ $id =~ ^C[A-Z2-7]{55}$ ]] || { echo "Invalid contract ID." >&2; exit 1; }
printf 'Token  %s\n' "$id" >&2
stellar contract invoke --network testnet --source "$source_key" --id "$policy" \
    --send=yes -- bind_token --token "$id" --operator "$owner" >&2
printf '%s\n' "$id"
