#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
source ../testnet.sh

id=${ID:-0}
account=${ACCOUNT:-$alice}
case "$1" in
    deploy)
        prepare_example "$admin" "$alice" "$bob" "$manager"
        deploy "$admin" out/collectible.wasm --uri "https://example.org/nft/" \
            --name Gallery --symbol ART --owner "$admin" ;;
    mint) call_contract "$admin" mint yes --to "$account" ;;
    mint_range) call_contract "$admin" mint_range yes --to "$account" --amount "${COUNT:-3}" ;;
    mint_with_royalty)
        call_contract "$admin" mint_with_royalty yes --to "$account" \
            --receiver "$manager" --basis_points "${BPS:-500}" ;;
    balance) call_contract "$alice" balance no --account "$account" ;;
    total_supply) call_contract "$alice" total_supply no ;;
    owner_of|token_uri) call_contract "$alice" "$1" no --token_id "$id" ;;
    royalty_info) call_contract "$alice" royalty_info no --token_id "$id" --sale_price "${PRICE:-10000}" ;;
    get_token_id) call_contract "$alice" get_token_id no --index "${INDEX:-0}" ;;
    get_owner_token_id)
        call_contract "$alice" get_owner_token_id no --owner "$account" --index "${INDEX:-0}" ;;
    transfer) call_contract "$alice" transfer yes --from "$alice" --to "$bob" --token_id "$id" ;;
    approve)
        ledger=$(latest_ledger)
        call_contract "$alice" approve yes --approver "$alice" --approved "$manager" \
            --token_id "$id" --live_until_ledger "$((ledger + 17280))" ;;
    transfer_from)
        call_contract "$manager" transfer_from yes --spender "$manager" \
            --from "$alice" --to "$bob" --token_id "$id" ;;
    burn) call_contract "$account" burn yes --from "$account" --token_id "$id" ;;
    *) fail "Unknown collection method." ;;
esac
