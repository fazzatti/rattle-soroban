#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
source ../testnet.sh

amount=${AMOUNT:-10000000}
account=${ACCOUNT:-$alice}
case ${ASSET:-native} in
    native) ;;
    rwa) id_file=out/rwa-vault-id.txt ;;
    *) fail "Choose ASSET=native or ASSET=rwa." ;;
esac

case "$1" in
    deploy)
        if [[ ${ASSET:-native} == rwa ]]; then
            [[ -s ../rwa/out/contract-id.txt ]] || fail "Deploy the RWA first with make -C ../rwa deploy."
            asset=$(<../rwa/out/contract-id.txt)
            validate_id "$asset"
        else
            asset=$(native_asset)
        fi
        prepare_example "$alice" "$bob"
        deploy "$alice" out/vault.wasm --name "Testnet Vault Share" --symbol TVS \
            --asset "$asset" --decimals_offset "${OFFSET:-0}" ;;
    deposit|mint)
        unit=assets
        if [[ $1 == mint ]]; then unit=shares; fi
        call_contract "$alice" "$1" yes "--$unit" "$amount" --receiver "$alice" --from "$alice" --operator "$alice" ;;
    withdraw|redeem)
        unit=assets
        if [[ $1 == redeem ]]; then unit=shares; fi
        call_contract "$alice" "$1" yes "--$unit" "$amount" --receiver "$alice" --owner "$alice" --operator "$alice" ;;
    balance) call_contract "$alice" balance no --account "$account" ;;
    total_assets|total_supply|query_asset|name|symbol|decimals) call_contract "$alice" "$1" no ;;
    preview_deposit|preview_withdraw|convert_to_shares) call_contract "$alice" "$1" no --assets "$amount" ;;
    preview_mint|preview_redeem|convert_to_assets) call_contract "$alice" "$1" no --shares "$amount" ;;
    max_deposit|max_mint) call_contract "$alice" "$1" no --receiver "$account" ;;
    max_redeem|max_withdraw) call_contract "$alice" "$1" no --owner "$account" ;;
    transfer) call_contract "$alice" transfer yes --from "$alice" --to "$bob" --amount "$amount" ;;
    approve)
        ledger=$(latest_ledger)
        call_contract "$alice" approve yes --owner "$alice" --spender "$bob" \
            --amount "$amount" --live_until_ledger "$((ledger + 17280))" ;;
    allowance) call_contract "$alice" allowance no --owner "$alice" --spender "$bob" ;;
    transfer_from)
        call_contract "$bob" transfer_from yes --spender "$bob" --from "$alice" --to "$bob" --amount "$amount" ;;
    *) fail "Unknown vault method." ;;
esac
