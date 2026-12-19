# Shared by the example scripts, run from the corresponding project directory.
set -euo pipefail

id_file=out/contract-id.txt

fail() {
    printf '  ✗ %s\n' "$1" >&2
    exit 1
}

validate_id() {
    [[ $1 =~ ^C[A-Z2-7]{55}$ ]] || fail "Invalid Testnet contract ID. Run make deploy again."
}

deploy() {
    local identity=$1 wasm=$2 id
    [[ -s $wasm ]] || fail "Missing $wasm. Run make build first."
    if ! stellar keys public-key "$identity" >/dev/null 2>&1; then
        stellar keys generate "$identity" --network testnet --fund
    fi
    # The compiler already optimized the Wasm before verification.
    local args=(--network testnet --source "$identity" --wasm "$wasm" --optimize=false)
    if [[ $# == 3 ]]; then
        local owner
        owner=$(stellar keys public-key "$identity")
        args+=(-- "--$3" "$owner")
    fi
    id=$(stellar contract deploy "${args[@]}")
    validate_id "$id"
    printf '%s\n' "$id" > "$id_file"
    printf '\n  ✓ Deployed to Stellar Testnet\n\n'
    printf '    Contract  %s\n    Saved in  %s\n' "$id" "$id_file"
    printf '    Explorer  https://lab.stellar.org/r/testnet/contract/%s\n' "$id"
}

call_contract() {
    local identity=$1 method=$2 send=$3 id
    [[ -s $id_file ]] || fail "No saved Testnet contract. Run make deploy first."
    id=$(<"$id_file")
    validate_id "$id"
    stellar contract invoke --network testnet --source "$identity" \
        --id "$id" --send="$send" -- "$method"
}
