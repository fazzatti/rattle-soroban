#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
source ../testnet.sh

case "$1" in
    deploy)
        prepare_example "$admin" "$alice"
        deploy "$admin" out/membership.wasm --admin "$admin" ;;
    grant)
        ledger=$(latest_ledger)
        call_contract "$admin" grant yes --member "$alice" --until "$((ledger + 17280))" ;;
    active) call_contract "$alice" active no --member "$alice" ;;
    revoke) call_contract "$admin" revoke yes --member "$alice" ;;
    *) fail "Choose deploy, grant, active or revoke." ;;
esac
