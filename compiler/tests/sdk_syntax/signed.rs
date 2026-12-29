//! Per-position authorization rules. The host is trusted to implement
//! validation. These obligations only check the SDK request and its place
//! in the traversal.
use crate::{contract, model, rejected};
use rattle_soroban::{compile, compile_unverified};

mod fixture;
use fixture::{checked, limits, SIGNED};

#[test]
fn a_success_checks_each_ordered_credential_once() {
    let source = checked();
    model(&source);
    let checked = compile(&contract(&source), true).unwrap().wasm;
    assert_eq!(checked, compile_unverified(&contract(SIGNED)).unwrap().wasm);
}

#[test]
fn explicit_digest_bytes_preserve_signed_replay_and_validation_operands() {
    // The body and its validates clause are lowered separately. The SDK
    // byte view must not disturb either ordered traversal.
    let source = checked().replace("digest.clone().into()", "digest.to_bytes().into()");
    model(&source);
    assert_eq!(
        compile_unverified(&contract(&source)).unwrap().wasm,
        compile_unverified(&contract(SIGNED)).unwrap().wasm
    );
    let wrong = source.replace(
        "&digest.to_bytes().into(), &current",
        "&current.key.clone().into(), &current",
    );
    let failure = rejected(&wrong);
    assert!(failure.contains("validates"), "{failure}");
}

#[test]
fn rejecting_every_first_signer_cannot_vacuously_satisfy_the_checks() {
    let body = checked().replace("if !e.storage()", "if i == 0 || !e.storage()");
    let err = compile(&contract(&body), true)
        .err()
        .expect("accepted an unreachable one-signature witness");
    assert!(err.contains("fold witness"), "{err}");
}

#[test]
fn position_membership_and_validation_operands_are_semantic() {
    for (from, to, label) in [
        (
            "previous.key >= current.key",
            "previous.key > current.key",
            "ensures",
        ),
        ("if !e.storage()", "if e.storage()", "ensures"),
        (
            "&current.sig",
            "&signatures.get_unchecked(0).sig",
            "validates",
        ),
        (
            "&current.key, &digest",
            "&signatures.get_unchecked(0).key, &digest",
            "validates",
        ),
        (
            "&digest.clone().into(), &current",
            "&current.key.clone().into(), &current",
            "validates",
        ),
        (
            "traps_if { signatures.is_empty() }",
            "traps_if { signatures.len()==1 }",
            "traps_if",
        ),
    ] {
        let err = rejected(&checked().replace(from, to));
        assert!(err.contains(label), "{from}: {err}");
    }
}

#[test]
fn early_success_skips_and_duplicate_requests_cannot_hide_in_the_signature_block() {
    for (from,to) in [
        ("return Err(Denied::Unknown);","return Ok(());"),
        ("return Err(Denied::Empty);","return Ok(());"),
        ("authenticate(&e,&digest,&signatures)?;", "let _ = authenticate(&e,&digest,&signatures);"),
        ("authenticate(&e,&digest,&signatures)?;", "authenticate(&e,&digest,&signatures)?; e.current_contract_address().require_auth();"),
        ("if !e.storage()", "e.current_contract_address().require_auth(); if !e.storage()"),
        ("if !e.storage()", "e.storage().instance().set(&Key::Count,&2u32); if !e.storage()"),
        ("if !e.storage()", "e.crypto().ed25519_verify(&current.key, &digest.clone().into(), &current.sig); if !e.storage()"),
        ("in 0..signatures.len() {\n        let", "in 1..signatures.len() {\n        let"),
    ] {
        let src=contract(&checked().replace(from,to));
        compile_unverified(&src).unwrap();
        let err=compile(&src,true).err().expect("accepted a bypass");
        assert!(err.contains("signature vector"),"{from}: {err}");
    }
}

#[test]
fn context_transitions_preserve_balances_on_every_other_token() {
    model(&limits());
}

#[test]
fn reviewed_policy_distinguishes_burn_from_approve_and_transfer() {
    // Reuse the actual Stellar contract clauses with this smaller
    // fixture's field, key and parameter names.
    let (_, review) = include_str!("../parity/stellar/rules/account.rules")
        .split_once("fn __check_auth\n")
        .unwrap();
    let rules = review
        .replace("DataKey::SignerCnt", "Key::Count")
        .replace("DataKey::Signer", "Key::Member")
        .replace("DataKey::SpendLimit", "Key::Cap")
        .replace("auth_context", "contexts")
        .replace("signature_payload", "digest")
        .replace("env.", "e.")
        .replace("&env,", "&e,")
        .replace(".public_key", ".key")
        .replace(".signature,", ".sig,");
    let policy = fixture::POLICY
        .replace(
            "c.fn_name!=symbol_short!(\"burn\")",
            "c.fn_name!=BURN_FN && c.fn_name!=TRANSFER_FN && c.fn_name!=APPROVE_FN",
        )
        .replace(
            "c.args.get(1)",
            "c.args.get(if c.fn_name==BURN_FN { 1 } else { 2 })",
        );
    let source = SIGNED
        .replace("// rules", &rules)
        .replace("// apply", fixture::APPLY)
        + &policy
        + r#"
        const BURN_FN: Symbol = symbol_short!("burn");
        const APPROVE_FN: Symbol = symbol_short!("approve");
        const TRANSFER_FN: Symbol = symbol_short!("transfer");"#;
    model(&source);
    for (from, to) in [
        (" && c.fn_name!=APPROVE_FN", ""),
        (" && c.fn_name!=TRANSFER_FN", ""),
        (
            "c.fn_name==BURN_FN { 1 } else { 2 }",
            "c.fn_name==BURN_FN { 2 } else { 1 }",
        ),
        ("Some(cap)\n", "Some(100i128)\n"),
    ] {
        let err = rejected(&source.replace(from, to));
        assert!(err.contains("Iteration j"), "{from}: {err}");
    }
}

#[test]
fn arbitrary_map_keys_and_predecessors_falsify_weaker_policies() {
    for (from, to) in [
        ("full=n==signatures.len()", "full=n<=signatures.len()"),
        ("if &item.contract==own", "if &item.contract!=own"),
        ("_=>return Err(Denied::Policy)", "_=>return Ok(())"),
        ("if spent<0 || spent>left", "if spent>left"),
        ("if spent<0 || spent>left", "if spent<0"),
        ("left-spent", "left"),
        ("left-spent", "left+spent"),
        (
            "remaining.set(c.contract,left-spent);",
            "remaining.set(own.clone(),left-spent);",
        ),
        (
            "remaining.set(c.contract,left-spent);",
            "remaining.set(c.contract,left-spent); remaining.set(own.clone(),0);",
        ),
        (
            "remaining.get(c.contract.clone())",
            "remaining.get(own.clone())",
        ),
        (
            "let spent:i128=c.args.get(1)",
            "let spent:i128=c.args.get(2)",
        ),
        ("remaining.set(c.contract,left-spent);", ""),
        (
            "if c.fn_name!=symbol_short!(\"burn\")",
            "if c.fn_name!=symbol_short!(\"deposit\")",
        ),
    ] {
        let src = limits().replace(from, to);
        let err = rejected(&src);
        assert!(
            err.contains("Iteration j") && err.contains("ensures"),
            "{from} -> {to}: {err}"
        );
    }
}

#[test]
fn credentials_and_contexts_have_independent_ranges_and_frames() {
    for (from,to) in [
        ("instance[Key::Cap(if let Context::Contract(c) = contexts.get_unchecked(j) { c.contract } else { e.current_contract_address() })]", "instance[Key::Cap(e.current_contract_address())]"),
        ("reads { instance[Key::Count] }","reads {}"),
    ]{
        let err=rejected(&limits().replace(from,to));
        assert!(err.contains("reads"),"{from}: {err}");
    }
    for (from, to) in [
        (
            "(j, previous, updated, token)",
            "(j, previous, previous, token)",
        ),
        (
            "(j, previous, updated, token)",
            "(i, previous, updated, token)",
        ),
        ("(j, previous, updated, token)", "(j, previous, updated)"),
        (
            "(j, previous, updated, token)",
            "(j, mut previous, updated, token)",
        ),
        (
            "(j, previous, updated, token)",
            "(k, previous, updated, token)",
        ),
        ("0..contexts.len()", "0..signatures.len()"),
        ("ensures { for (j,", "modifies { for (j,"),
    ] {
        let err = crate::error(&limits().replacen(from, to, 1));
        assert!(err.contains("four fresh bindings"), "{from}: {err}");
    }
}

#[test]
fn additional_effects_and_map_resets_cannot_be_hidden_between_phases() {
    for (from, to) in [
        (
            "let n=e.storage()",
            "e.current_contract_address().require_auth(); let n=e.storage()",
        ),
        (
            "if full {return",
            "e.current_contract_address().require_auth(); if full {return",
        ),
        (
            "if full {return",
            "e.storage().instance().set(&Key::Count,&2u32); if full {return",
        ),
        (
            "if full {return",
            "*remaining=Map::<Address,i128>::new(e); if full {return",
        ),
        (
            "authorize(&e,&context,&own,full,&mut remaining)?;",
            "let _=authorize(&e,&context,&own,full,&mut remaining);",
        ),
    ] {
        let body = contract(&limits().replace(from, to));
        compile_unverified(&body).unwrap();
        let err = compile(&body, true)
            .err()
            .expect("accepted hidden control flow");
        assert!(err.contains("context iterator"), "{from}: {err}");
    }
}

#[test]
fn a_pre_state_claim_cannot_consult_the_updated_policy() {
    for (from,to) in [
        ("instance[Key::Cap(if let Context::Contract(c)", "if updated.contains_key(token) { instance[Key::Count] }; instance[Key::Cap(if let Context::Contract(c)"),
        ("previous.get(token) == updated.get(token)", "previous.get(token) == old(updated.get(token))"),
    ]{
        let err=crate::error(&limits().replace(from,to));
        assert!(err.contains("only available after"),"{from}: {err}");
    }
}

#[test]
fn context_bindings_require_a_new_empty_map() {
    for (from,to,reason) in [
        ("let mut remaining=Map::<Address,i128>::new(&e);","let mut remaining=Map::<Address,i128>::new(&e); let unused=1u32;", "fresh Map::new"),
        ("let mut remaining=Map::<Address,i128>::new(&e);","let mut remaining=Map::<Address,i128>::from_array(&e,[(e.current_contract_address(),2i128)]);", "empty"),
        ("for context in contexts.iter() {", "e.current_contract_address().require_auth(); for context in contexts.iter() {","four fresh bindings"),
    ] {
        let source = limits().replace(from,to);
        let err=crate::error(&source);
        assert!(err.contains(reason),"{from}: {err}");
    }
}

#[test]
fn replay_saves_distinct_entry_signature_context_and_map_seed_queries() {
    use std::fs;
    let body = fixture::limits();
    let source = format!(
        "#![dialect(Rust)]\n#![soroban]\nuse soroban_sdk::*;\n#[contract] pub struct Test;\n{body}"
    );
    let compiled = compile(&source, true).unwrap();
    let hash = rattle_soroban::verifier::digest(&compiled.wasm);
    let dir = std::env::temp_dir().join(format!("signed-policy-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    rattle_soroban::verifier::verify(
        &compiled.wasm,
        &compiled.checks.unwrap().contracts,
        Some(&dir),
    )
    .unwrap();
    let mut queries = std::collections::BTreeSet::new();
    for name in [
        "__check_auth",
        "__check_auth.item",
        "__check_auth.context",
        "induction/__check_auth/empty_map",
    ] {
        let text = fs::read_to_string(dir.join(format!("{name}.smt2"))).unwrap();
        let (header, query) = text.split_once('\n').unwrap();
        assert!(header.ends_with(&hash));
        assert!(queries.insert(query.to_owned()), "duplicate query {name}");
        let solver = z3::Solver::new();
        solver.load_smtlib2(text).unwrap();
        assert_eq!(solver.get_assertions().len(), 1);
        assert_eq!(solver.check(), z3::SatResult::Unsat, "{name}");
    }
    fs::remove_dir_all(dir).unwrap();
}
