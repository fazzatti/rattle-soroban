#!/usr/bin/env bash
set -euo pipefail

if [[ $0 == */* ]]; then
    cd -- "${0%/*}"
fi
source ../testnet.sh

[[ $# == 1 ]] || fail "Usage: bash testnet.sh deploy|get|increment|restricted_get|restricted_increment"
case "$1" in
    deploy) deploy rattle-counter out/counter.wasm --owner rattle-counter ;;
    get|restricted_get) call_contract rattle-counter "$1" no ;;
    increment|restricted_increment) call_contract rattle-counter "$1" yes ;;
    *) fail "Usage: bash testnet.sh deploy|get|increment|restricted_get|restricted_increment" ;;
esac
