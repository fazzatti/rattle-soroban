//! Exercise the examples as actual client contracts. A parser error, a
//! timeout and an unrelated failed property are not successful detections.
use rattle_soroban::{analyze_source, compile_for, compile_function, OptimizationGoal};

const TOKEN: &str = include_str!("../../examples/sep41/token.rt");
const RWA: &str = include_str!("../../examples/rwa/rwa.rt");
const POLICY: &str = include_str!("../../examples/rwa/policy.rt");
const VAULT: &str = include_str!("../../examples/vault/vault.rt");
const NFT: &str = include_str!("../../examples/collectible/collectible.rt");

fn check_both(source: &str) {
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let output = compile_for(source, true, goal).unwrap();
        output
            .checks
            .unwrap()
            .verify_wasm(&output.wasm, None, None)
            .unwrap();
    }
}

#[test]
fn the_read_bound_covers_the_actual_key_including_the_last_nft_slot() {
    detects(
        NFT,
        "transfer",
        "Tokens[(from, Count[from] - 1)]",
        "Tokens[(to, Count[from] - 1)]",
        "read of",
    );
    detects(
        VAULT,
        "withdraw",
        "\n            Expiry[(owner, operator)]\n",
        "\n            Expiry[(operator, owner)]\n",
        "read of",
    );
    detects(
        RWA,
        "batch_transfer",
        "Frozen[recipients[i]];",
        "Frozen[from];",
        "read of",
    );
}

#[test]
fn both_token_artifacts() {
    check_both(TOKEN)
}
#[test]
fn both_policy_artifacts() {
    check_both(POLICY)
}
#[test]
fn both_regulated_artifacts() {
    check_both(RWA)
}
#[test]
fn both_vault_artifacts() {
    check_both(VAULT)
}
#[test]
fn both_collectible_artifacts() {
    check_both(NFT)
}

fn changed(src: &str, old: &str, new: &str) -> String {
    assert!(src.contains(old), "missing fixture text {old}");
    src.replacen(old, new, 1)
}

fn detects(src: &str, name: &str, old: &str, new: &str, kind: &str) {
    let candidate = changed(src, old, new);
    let m = compile_function(&candidate, name)
        .unwrap_or_else(|e| panic!("{name} failed compilation: {e}"));
    let error = m
        .checks
        .unwrap()
        .verify_wasm(&m.wasm, None, None)
        .err()
        .unwrap_or_else(|| panic!("{name}: accepted {old} => {new}"))
        .to_string();
    assert!(
        error.contains(name) && error.contains(kind),
        "{name} expected {kind}: {error}"
    );
}

fn diagnostic(text: &str, old: &str, new: &str, reason: &str) {
    let err = analyze_source(&changed(text, old, new)).unwrap_err();
    assert!(err.contains(reason), "{old} expected {reason}: {err}");
}

#[test]
fn the_five_examples_have_121_checked_exports_and_proof_only_edits() {
    let mut entries = 0;
    for example in [TOKEN, RWA, POLICY, VAULT, NFT] {
        entries += analyze_source(example).unwrap().exports.len();
        for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
            let m = compile_for(example, true, goal).unwrap();
            assert_eq!(m.wasm, compile_for(example, false, goal).unwrap().wasm);
            if example == TOKEN {
                let review = m
                    .checks
                    .as_ref()
                    .unwrap()
                    .review(&m.wasm, None, Some("sep41@0.5.2"))
                    .unwrap();
                review.expand();
                review.explain();
            } else if example == VAULT || example == RWA {
                let review = m
                    .checks
                    .as_ref()
                    .unwrap()
                    .review(&m.wasm, None, None)
                    .unwrap();
                review.expand();
                review.explain();
            }
        }
    }
    assert_eq!(entries, 121);
    assert!(VAULT.matches("response(price)").count() >= 10);
    assert!(!(0..10).any(|n| VAULT.contains(&format!("response({n})"))));
}

#[test]
fn renewal_identity_and_error_priority_are_more_specific_than_legacy_permissions() {
    detects(
        TOKEN,
        "balance",
        "store.extend_ttl(&key, BALANCE_TTL_THRESHOLD, BALANCE_EXTEND_AMOUNT);",
        "",
        "renews",
    );
    detects(
        TOKEN,
        "approve",
        "amount >= 0, FungibleTokenError::LessThanZero",
        "amount >= 0, FungibleTokenError::InvalidLiveUntilLedger",
        "contract error 103",
    );
    detects(
        TOKEN,
        "approve",
        "store.extend_ttl(&key, live_for, live_for);",
        "",
        "renews",
    );
    detects(
        TOKEN,
        "allowance",
        "if data.live_until_ledger < env.ledger()",
        "if data.live_until_ledger <= env.ledger()",
        "remaining",
    );
    detects(
        POLICY,
        "verify_identity",
        ".unwrap_or(0)\n                > env.ledger().timestamp(),\n            PolicyError::Expired",
        ".unwrap_or(0)\n                > env.ledger().timestamp(),\n            PolicyError::Country",
        "contract error 3",
    );
    detects(NFT,"get_approved","Some(\n                persistent\n                    .get::<_, Address>(&DataKey::Approved(token_id))\n                    .unwrap(),\n            )",
        "Some(Self::owner_of(env.clone(), token_id))","result.unwrap()");
}

#[test]
fn a_change_in_spending_or_authority_loses_a_token_obligation() {
    detects(
        TOKEN,
        "transfer_from",
        "spend(&env, from.clone(), spender, amount);",
        "if from != to { spend(&env, from.clone(), spender, amount); }",
        "grant",
    );
    detects(
        TOKEN,
        "transfer_from",
        "spender.require_auth();",
        "from.require_auth();",
        "requires_auth",
    );
    detects(TOKEN,"transfer_from","debit(&env, from.clone(), amount);\n        credit(&env, to.clone(), amount);",
        "debit(&env, from.clone(), amount); debit(&env, from.clone(), amount); credit(&env, to.clone(), amount);","fungible::move_exact");
    detects(
        TOKEN,
        "burn_from",
        "data.amount - amount, data.live_until_ledger",
        "data.amount, data.live_until_ledger",
        "grant",
    );
    detects(
        TOKEN,
        "transfer",
        "if muxed_id.is_some() {",
        "if muxed_id.is_some() && muxed_id.unwrap() > 0 {",
        "emits",
    );
    detects(
        RWA,
        "batch_transfer",
        "amounts.get_unchecked(i), false, None",
        "0i128, false, None",
        "move_exact",
    );
}

#[test]
fn economic_rules_detect_the_wrong_snapshot_and_direction() {
    detects(
        VAULT,
        "redeem",
        "vault::redeem_floor(result, shares, old(Supply), Virtual, response(price))",
        "vault::redeem_floor(result, shares, old(Supply), Virtual, response(limit))",
        "redeem_floor",
    );
    detects(
        VAULT,
        "preview_withdraw",
        "divisor.sub(&I256::from_i32(env, 1))",
        "I256::from_i32(env, 0)",
        "withdraw_ceil",
    );
    detects(
        VAULT,
        "transfer_from",
        "&(remaining - shares),",
        "&remaining,",
        "grant",
    );
    detects(
        RWA,
        "approve",
        "persistent.set(&DataKey::Expiry(key), &live_until_ledger);",
        "",
        "grant",
    );
}

#[test]
fn inverse_index_changes_are_detected_even_if_owner_and_supply_still_match() {
    detects(
        NFT,
        "transfer",
        "persistent.set(&DataKey::Index(other), &i);",
        "persistent.set(&DataKey::Index(other), &last);",
        "preserve invariant",
    );
    detects(
        NFT,
        "transfer",
        "env.storage().persistent().remove(&DataKey::Approved(id));",
        "",
        "clear_approval",
    );
    detects(
        NFT,
        "burn",
        "persistent.set(&DataKey::GlobalIndex(other), &i);",
        "persistent.set(&DataKey::GlobalIndex(other), &last);",
        "preserve invariant",
    );
    detects(
        NFT,
        "mint_range",
        "persistent.set(&DataKey::GlobalIndex(id), &(pos + i));",
        "persistent.set(&DataKey::GlobalIndex(id), &pos);",
        "preserve invariant",
    );
}

#[test]
fn invalid_storage_bindings_and_arbitrary_formula_names_are_diagnostics() {
    diagnostic(
        VAULT,
        "vault::mint_ceil",
        "vault::mint_floor",
        "unknown vault price rule",
    );
    diagnostic(
        VAULT,
        "grant::split(Allowance[(owner, spender)], Expiry[(owner, spender)])",
        "grant::split(Allowance[(owner, spender)], Expiry[(spender, owner)])",
        "same (owner, spender)",
    );
    diagnostic(
        VAULT,
        "grant::split(Allowance[(owner, spender)]",
        "grant::other(Allowance[(owner, spender)]",
        "use grant::split",
    );
    diagnostic(
        VAULT,
        "grant::split(Allowance[(owner, spender)]",
        "grant::split(Allowance[spender]",
        "grant keys",
    );
    diagnostic(
        VAULT,
        "grant::split(Allowance[(owner, spender)]",
        "grant::split(Allowance",
        "bind a grant",
    );
    diagnostic(
        TOKEN,
        "grant::remaining(Allowance[pair(from, spender)])",
        "grant::remaining(Allowance[allowance_data(&env, from, spender)])",
        "grant key",
    );
    diagnostic(
        TOKEN,
        "grant::remaining(Allowance[pair(from, spender)])",
        "grant::remaining(Balance[from])",
        "expected a grant record table",
    );
    diagnostic(
        TOKEN,
        "grant::remaining(Allowance[pair(from, spender)])",
        "grant::remaining(Allowance)",
        "bind a grant",
    );
    diagnostic(
        NFT,
        "Owner, Count, Index, Tokens, GlobalIndex,",
        "Owner, Count, Index, Tokens, Index,",
        "distinct storage bindings",
    );
    diagnostic(
        NFT,
        "nft::owner(Owner, token_id, to)",
        "nft::owner(Owner, token_id, from.clone())",
        "bind a parameter",
    );
    diagnostic(
        TOKEN,
        "burned(Burn) == ISSUANCE",
        "burned(Burn) == OTHER",
        "issuance must",
    );
}

#[test]
fn a_user_cannot_certify_a_profile_by_matching_function_names_alone() {
    let check = |src: &str, profile: &str, reason: &str| {
        let m = compile_for(src, true, OptimizationGoal::Cpu).unwrap();
        let err = m
            .checks
            .unwrap()
            .review(&m.wasm, None, Some(profile))
            .err()
            .unwrap()
            .to_string();
        assert!(err.contains(reason), "{err}");
    };
    let p = "sep41@0.5.2";
    check(TOKEN, "sep41", "unknown verification profile");
    check(POLICY, p, "missing export allowance");
    check(
        &changed(
            TOKEN,
            "        reads { Allowance[pair(from, spender)] }",
            "",
        ),
        p,
        "needs reads",
    );
    check(
        &changed(
            TOKEN,
            "        requires_auth { from }",
            "        requires_auth { spender }",
        ),
        p,
        "authorization",
    );
    check(
        &changed(TOKEN, "        emits { Burn(from, amount) }", ""),
        p,
        "needs emits",
    );
    check(
        &changed(
            TOKEN,
            "pub fn balance(env: Env, id: Address)",
            "pub fn balance(env: Env, id: Address, other: u32)",
        ),
        p,
        "unexpected signature",
    );
}

#[test]
fn adapters_reject_retargeted_keys_and_wrong_durability() {
    diagnostic(
        RWA,
        "uneven: recipients.len() != amounts.len() => RWAError::BatchSizeMismatch",
        "prefix: recipients.len() == amounts.len()",
        "inside a per-item rule",
    );
    diagnostic(
        TOKEN,
        "AllowanceKey { owner, spender }",
        "AllowanceKey { owner: spender, spender: owner }",
        "grant key",
    );
    diagnostic(
        TOKEN,
        "AllowanceKey { owner, spender }",
        "AllowanceKey { owner, spender: owner }",
        "grant key",
    );
    diagnostic(
        TOKEN,
        "AllowanceKey { owner, spender }",
        "{ let a = spender; AllowanceKey { owner, spender: a } }",
        "grant key",
    );
    diagnostic(
        &TOKEN.replace(".temporary()", ".persistent()"),
        "grant::remaining",
        "grant::remaining",
        "temporary grant record",
    );
    diagnostic(
        VAULT,
        "vault::scale(Virtual, decimals_offset)",
        "vault::hypothetical(Virtual, Virtual, Virtual, Virtual, Virtual)",
        "unknown vault price",
    );
    detects(
        VAULT,
        "__constructor",
        "scale *= 10;",
        "scale *= 9;",
        "vault::scale",
    );
    detects(
        POLICY,
        "transferred",
        "unwrap_or(0) + amount;",
        "unwrap_or(0) + (amount - amount);",
        "Sent",
    );
}

#[test]
fn the_diagnostic_displays_the_key_alias_and_initial_grant_fields() {
    let src = TOKEN.replacen(
        "spend(&env, from.clone(), spender, amount);",
        "if from != to { spend(&env, from.clone(), spender, amount); }",
        1,
    );
    let m = compile_function(&src, "transfer_from").unwrap();
    let error = m
        .checks
        .unwrap()
        .verify_wasm(&m.wasm, None, None)
        .unwrap_err()
        .to_string();
    for detail in [
        "Initial ",
        "owner = address",
        "spender = address",
        "amount = ",
        "live_until_ledger = 80",
        "amount = 7",
        "Ledger",
    ] {
        assert!(error.contains(detail), "missing {detail} in {error}");
    }
    for (label, value) in [
        ("Equality left side", "7"),
        ("Equality right side", "4"),
        ("Argument amount", "3"),
        ("Ledger", "80"),
    ] {
        assert!(
            error
                .lines()
                .any(|line| line.contains(label) && line.ends_with(value)),
            "{error}"
        );
    }
}
