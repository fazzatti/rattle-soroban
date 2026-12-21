#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
source ../testnet.sh

id=${ID:-1}
case "$1" in
    deploy)
        prepare_example "$admin" "$alice"
        asset=$(native_asset)
        deploy "$admin" out/invoice.wasm --merchant "$admin" --asset "$asset" ;;
    create)
        call_contract "$admin" create yes --id "$id" --payer "$alice" \
            --amount "${AMOUNT:-10000000}" --expiry "$(($(date +%s) + 86400))" ;;
    get) call_contract "$alice" get no --id "$id" ;;
    pay) call_contract "$alice" pay yes --id "$id" ;;
    cancel) call_contract "$admin" cancel yes --id "$id" ;;
    *) fail "Choose deploy, create, get, pay or cancel." ;;
esac
