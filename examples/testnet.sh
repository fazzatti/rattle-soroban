# Shared Stellar Testnet helpers. Run an example's make targets from its directory.
set -euo pipefail

id_file=out/contract-id.txt

fail() {
    printf '  ✗ %s\n' "$1" >&2
    exit 1
}

validate_id() {
    [[ $1 =~ ^C[A-Z2-7]{55}$ ]] || fail "Invalid Testnet contract ID. Run make deploy again."
}

prepare_identity() {
    local alias=$1
    if ! stellar keys public-key "$alias" >/dev/null 2>&1; then
        stellar keys generate "$alias" --network testnet --fund >/dev/null
    fi
}

deploy() {
    local identity=$1 wasm=$2 id
    shift 2
    [[ -s $wasm ]] || fail "Missing $wasm. Run make build first."
    prepare_identity "$identity"
    # Keep the exact bytes approved by the compiler.
    local args=(--network testnet --source "$identity" --wasm "$wasm" --optimize=false)
    if [[ $# -gt 0 ]]; then args+=(-- "$@"); fi
    id=$(stellar contract deploy "${args[@]}")
    validate_id "$id"
    printf '%s\n' "$id" > "$id_file"
    printf '\n  ✓ Deployed to Stellar Testnet\n\n'
    printf '    Contract  %s\n    Saved in  %s\n' "$id" "$id_file"
    printf '    Explorer  https://stellar.expert/explorer/testnet/contract/%s\n' "$id"
}

call_contract() {
    local identity=$1 method=$2 send=$3 id
    shift 3
    [[ -s $id_file ]] || fail "No saved Testnet contract. Run make deploy first."
    id=$(<"$id_file")
    validate_id "$id"
    stellar contract invoke --network testnet --source "$identity" \
        --id "$id" --send="$send" -- "$method" "$@"
}

# Use distinct identities for each role. Keep secrets in Stellar CLI's store.
admin=rattle-beta-admin
manager=rattle-beta-manager
alice=rattle-beta-alice
bob=rattle-beta-bob

prepare_example() {
    local alias
    for alias in "$@"; do prepare_identity "$alias"; done
}

latest_ledger() {
    local json
    json=$(stellar ledger latest --network testnet --output json)
    [[ $json =~ \"sequence\"[[:space:]]*:[[:space:]]*\"?([0-9]+) ]] || fail "Cannot read the latest ledger."
    printf '%s\n' "${BASH_REMATCH[1]}"
}

native_asset() {
    stellar contract id asset --network testnet --asset native
}

# Compare before replay. Keep the local artifact intact on any failure.
fetch_matching() (
    local name=$1 file=$2 id dir
    [[ -s $file ]] || fail "No saved Testnet contract. Run make deploy first."
    id=$(<"$file")
    validate_id "$id"
    dir=$(mktemp -d)
    trap 'rm -f "$dir/deployed.wasm"; rmdir "$dir"' EXIT
    stellar contract fetch --network testnet --id "$id" --out-file "$dir/deployed.wasm"
    cmp -s "$dir/deployed.wasm" "out/$name.wasm" || fail "The deployed $name Wasm differs from the local build."
    printf '  ✓ Testnet bytes match %s\n' "$id"
)
