#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
source ../testnet.sh

policy_file=out/policy-id.txt
account=${ACCOUNT:-$alice}
amount=${AMOUNT:-10000000}
replacement=${REPLACEMENT:-rattle-beta-replacement}

bind_policy() {
    [[ -s $id_file ]] || fail "No saved token. Run make deploy first."
    local token
    token=$(<"$id_file")
    validate_id "$token"
    id_file=$policy_file call_contract "$admin" bind_token yes --token "$token" --operator "$admin"
}

case "$1" in
    deploy)
        prepare_example "$admin" "$manager" "$alice" "$bob"
        id_file=$policy_file deploy "$admin" out/policy.wasm --admin "$admin" --issuer "$manager"
        deploy "$admin" out/rwa.wasm --name "Testnet Participation Unit" --symbol TPU \
            --admin "$admin" --manager "$manager" --compliance "$(<"$policy_file")" \
            --identity_verifier "$(<"$policy_file")"
        bind_policy ;;
    bind) bind_policy ;;
    enroll|revoke)
        until=0
        if [[ $1 == enroll ]]; then
            if [[ $account == rattle-beta-replacement ]]; then prepare_identity "$account"; fi
            until=$(($(date +%s) + 604800))
        fi
        id_file=$policy_file call_contract "$manager" set_eligibility yes --account "$account" --country 1 --until "$until" ;;
    check) id_file=$policy_file call_contract "$alice" is_eligible no --account "$account" ;;
    mint) call_contract "$manager" mint yes --to "$account" --amount "${AMOUNT:-100000000}" --operator "$manager" ;;
    batch_mint)
        [[ $amount =~ ^[1-9][0-9]*$ ]] || fail "Use a positive integer amount."
        recipients=$(printf '["%s","%s"]' "$(stellar keys public-key "$alice")" "$(stellar keys public-key "$bob")")
        call_contract "$manager" batch_mint yes --to_list "$recipients" --amounts "[\"$amount\",\"$amount\"]" --operator "$manager" ;;
    burn) call_contract "$manager" burn yes --user_address "$account" --amount "$amount" --operator "$manager" ;;
    transfer) call_contract "$alice" transfer yes --from "$alice" --to "$bob" --amount "$amount" ;;
    forced_transfer)
        call_contract "$manager" forced_transfer yes --from "$bob" --to "$alice" --amount "$amount" --operator "$manager" ;;
    approve_recovery)
        until=$(($(date +%s) + 3600))
        id_file=$policy_file call_contract "$admin" approve_recovery yes \
            --account "$account" --target "$replacement" --until "$until" ;;
    recovery_target) id_file=$policy_file call_contract "$alice" recovery_target no --account "$account" ;;
    cancel_recovery) id_file=$policy_file call_contract "$admin" cancel_recovery yes --account "$account" ;;
    recover_balance)
        call_contract "$manager" recover_balance yes --old_account "$account" --new_account "$replacement" --operator "$manager" ;;
    balance) call_contract "$alice" balance no --account "$account" ;;
    total_supply|name|symbol|decimals|paused|compliance|identity_verifier) call_contract "$alice" "$1" no ;;
    freeze|unfreeze)
        value=false
        if [[ $1 == freeze ]]; then value=true; fi
        call_contract "$manager" set_address_frozen yes --user_address "$account" --freeze "$value" --operator "$manager" ;;
    lock|unlock)
        method=freeze_partial_tokens
        if [[ $1 == unlock ]]; then method=unfreeze_partial_tokens; fi
        call_contract "$manager" "$method" yes --user_address "$account" --amount "$amount" --operator "$manager" ;;
    pause|unpause) call_contract "$admin" "$1" yes --caller "$admin" ;;
    approve)
        ledger=$(latest_ledger)
        call_contract "$alice" approve yes --owner "$alice" --spender "$bob" \
            --amount "$amount" --live_until_ledger "$((ledger + 17280))" ;;
    allowance) call_contract "$alice" allowance no --owner "$alice" --spender "$bob" ;;
    transfer_from)
        call_contract "$bob" transfer_from yes --spender "$bob" --from "$alice" --to "$bob" --amount "$amount" ;;
    *) fail "Unknown RWA method." ;;
esac
