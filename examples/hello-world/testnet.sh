#!/usr/bin/env bash
set -euo pipefail

if [[ $0 == */* ]]; then
    cd -- "${0%/*}"
fi
source ../testnet.sh

[[ $# == 1 ]] || fail "Usage: bash testnet.sh deploy|hello"
case "$1" in
    deploy) deploy rattle-hello out/hello.wasm ;;
    hello)
        result=$(call_contract rattle-hello hello yes)
        case "$result" in
            '"Hello, World!"'|'Hello, World!') printf '%s\n' 'Hello, World!' ;;
            *) fail "Unexpected hello() result: $result" ;;
        esac
        ;;
    *) fail "Usage: bash testnet.sh deploy|hello" ;;
esac
