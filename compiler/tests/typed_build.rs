//! Full builds require an upstream theorem, then a proof over the emitted
//! module. No host simulation or signing keys are involved in these tests.
#[path = "support/case.rs"]
mod case;
use case::{Case, CLI};
use std::{fs, process::Command};

#[test]
fn memory_build_replay_binds_the_selected_plan_to_the_exact_module() {
    let source = include_str!("../../examples/sep41/token.rt");
    let c = Case::new();
    c.build(
        source,
        &["--optimize-for", "memory", "--smt-dir", "proof"],
        None,
    );
    let wasm = fs::read(c.out()).unwrap();
    let original = c.0.join("proof/spec.json");
    let mut spec: serde_json::Value =
        serde_json::from_slice(&fs::read(&original).unwrap()).unwrap();
    assert_eq!(spec[0]["optimization"], "memory");
    assert_eq!(spec[0]["typed"], source);
    let replay = || {
        let mut cmd = Command::new(CLI);
        cmd.args(["verify", "proof/spec.json", "out/test.wasm"]);
        cmd
    };
    c.run(&mut replay(), None);
    spec[0].as_object_mut().unwrap().remove("optimization");
    fs::write(&original, serde_json::to_vec(&spec).unwrap()).unwrap();
    c.run(&mut replay(), Some("canonical module"));
    let result = Command::new(CLI)
        .current_dir(&c.0)
        .args(["build", "test.rt", "--optimize-for", "cpu", "--unverified"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    // An unverified build must leave the verified memory artifact intact.
    let cpu_path = "out/unverified/test.wasm";
    let cpu = fs::read(c.0.join(cpu_path)).unwrap();
    assert!(cpu == rattle_soroban::compile_unverified(source).unwrap().wasm);
    assert_ne!(cpu, wasm);
    assert!(fs::read(c.out()).unwrap() == wasm);
    c.run(
        Command::new(CLI).args(["verify", "proof/spec.json", cpu_path]),
        None,
    );
    spec[0]["optimization"] = "memory".into();
    spec[0].as_object_mut().unwrap().remove("typed");
    fs::write(&original, serde_json::to_vec(&spec).unwrap()).unwrap();
    c.run(
        &mut replay(),
        Some("requires a typed Soroban specification"),
    );
    c.build(
        source,
        &["--optimize-for", "gas"],
        Some("Choose cpu or memory"),
    );
    c.build(
        source,
        &["--optimize-for", "cpu", "--optimize-for", "memory"],
        Some("Rattle Soroban"),
    );
}

#[test]
fn the_rwa_prover_checks_both_sides_of_a_transfer() {
    let c = Case::new();
    let output = c.build(
        include_str!("../../examples/rwa/rwa.rt"),
        &["--smt-dir", "proof", "--verbose"],
        None,
    );
    assert!(output.contains("Rattle / AnTT"));
    let model = fs::read_to_string(c.0.join("proof/model.rt")).unwrap();
    assert!(model.contains("claim_transfer_0"));
    assert!(model.contains("claim_transfer_1("));
    assert!(model.contains("claim_transfer_2("));
    assert!(model.contains("claim_transfer_3"));
    assert!(model.contains(" +ℤ "));
    assert!(model.contains(" -ℤ "));
    let replay = c.run(
        Command::new(CLI).args([
            "verify",
            "proof/spec.json",
            "out/test.wasm",
            "--smt-dir",
            "replay",
        ]),
        None,
    );
    assert!(replay.contains("forced_transfer"));
    assert!(c.0.join("replay/transfer.smt2").is_file());
    assert!(model.contains("each_claim_batch_transfer_0("));
    assert!(model.contains("each_claim_batch_transfer_1("));
    assert!(model.contains("each_claim_batch_transfer_2("));
    for name in ["batch_transfer.smt2", "batch_transfer.item.smt2"] {
        let before = fs::read_to_string(c.0.join("proof").join(name)).unwrap();
        let after = fs::read_to_string(c.0.join("replay").join(name)).unwrap();
        assert!(before.contains("check-sat") && after.contains("check-sat"));
        let stem = name.strip_suffix(".smt2").unwrap();
        for (folder, body) in [("proof", &before), ("replay", &after)] {
            let path = c.0.join(folder);
            let index: serde_json::Value =
                serde_json::from_slice(&fs::read(path.join("queries.json")).unwrap()).unwrap();
            let sha = rattle_soroban::verifier::digest;
            let digest = sha(&fs::read(c.0.join("out/test.wasm")).unwrap());
            assert!(body.starts_with(&format!("; {stem} counterexample, wasm sha256 {digest}\n")));
            assert_eq!(index["format"], 1);
            assert_eq!(index["wasm_sha256"], digest);
            assert_eq!(
                index["spec_sha256"],
                sha(&fs::read(path.join("spec.json")).unwrap())
            );
            assert_eq!(index["queries"][name], sha(body.as_bytes()));
        }
        assert_eq!(before.contains("arg_i "), name.contains(".item."));
        assert_eq!(after.contains("arg_i "), name.contains(".item."));
    }
}

#[test]
fn the_vault_build_proves_the_share_transition_and_saves_the_price_checks() {
    let c = Case::new();
    let output = c.build(
        include_str!("../../examples/vault/vault.rt"),
        &["--smt-dir", "proof"],
        None,
    );
    assert!(output.contains("deposit"));
    assert!(!output.contains("Z3"));
    let model = fs::read_to_string(c.0.join("proof/model.rt")).unwrap();
    assert!(model.contains("claim_deposit_2"));
    assert!(model.contains("claim_redeem_3"));
    let proof = c.0.join("proof/receipt.json");
    let module =
        rattle_soroban::compile(include_str!("../../examples/vault/vault.rt"), true).unwrap();
    // Read via the same CLI that made the receipt. Its identity and all
    // price lemmas must still be bound to this version of the vault.
    let review = c.run(
        Command::new(CLI).args(["verify", "test.rt", "--compare", proof.to_str().unwrap()]),
        None,
    );
    assert!(review.contains("Previous guarantees retained"));
    assert_eq!(module.wasm, fs::read(c.out()).unwrap());
    let query = fs::read_to_string(c.0.join("proof/preview_deposit.smt2")).unwrap();
    assert!(query.contains("host_call"));
    assert!(query.contains("check-sat"));
    let replay = z3::Solver::new();
    replay.load_smtlib2(query).unwrap();
    assert_eq!(replay.get_assertions().len(), 1);
    assert_eq!(replay.check(), z3::SatResult::Unsat);
}

#[test]
fn invoices_compile_and_replay_with_typed_records() {
    let c = Case::new();
    c.build(
        include_str!("../../examples/invoice/invoice.rt"),
        &["--smt-dir", "proof"],
        None,
    );
    c.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm", "--verbose"]),
        None,
    );
}

#[test]
fn membership_compiles_with_exclusive_ledger_deadlines() {
    let c = Case::new();
    c.build(
        include_str!("../../examples/membership/membership.rt"),
        &[],
        None,
    );
    assert!(c.out().is_file());
}

#[test]
fn an_incorrect_signed_amount_is_rejected_by_both_checks() {
    let c = Case::new();
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn credit(amount: i128) -> i128
    ensures { result == amount + 1 }
{ amount + 2 }"#;
    let error = c.build(source, &["--verbose"], Some("Verification failed"));
    assert!(error.contains("Rattle / AnTT could not prove"));
    assert!(error.contains("claim_credit_0"));
    assert!(error.contains("amount + 1"));
    assert!(!c.out().exists());
}

#[test]
fn both_provers_reject_an_incorrect_first_conjunct() {
    let c = Case::new();
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn credit(amount: i128) -> i128
    ensures { result == amount + 2 && result == amount + 1 }
{ amount + 1 }"#;
    let error = c.build(source, &["--verbose"], Some("Verification failed"));
    assert!(error.contains("Rattle / AnTT could not prove"), "{error}");
    assert!(error.contains("claim_credit_0"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn both_provers_reject_an_incorrect_second_conjunct() {
    let c = Case::new();
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn credit(amount: i128) -> i128
    ensures { result == amount + 1 && result == amount + 2 }
{ amount + 1 }"#;
    let error = c.build(source, &["--verbose"], Some("Verification failed"));
    assert!(error.contains("Rattle / AnTT could not prove"), "{error}");
    assert!(error.contains("claim_credit_0_part_1"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn the_identity_and_compliance_policy_verifies_independently_of_the_token() {
    let c = Case::new();
    let output = c.build(
        include_str!("../../examples/rwa/policy.rt"),
        &["--smt-dir", "proof"],
        None,
    );
    assert!(output.contains("verify_identity"));
    assert!(output.contains("transferred"));
    assert!(c.0.join("proof/created.smt2").is_file());
}

#[test]
fn the_two_proof_passes_reject_the_wrong_event_order() {
    let c = Case::new();
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contractevent(open)] struct Open{n:u32}
#[contractevent(close)] struct Close{n:u32}
#[contract] pub fn settle(n:u32)
    emits { Open(n), Close(n) }
{
    Close::emit(n);
    Open::emit(n);
}"#;
    let error = c.build(source, &["--verbose"], Some("Verification failed"));
    assert!(error.contains("frame_settle"), "{error}");
    assert!(error.contains("Rattle / AnTT could not prove"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn the_greeting_is_verified_in_the_typed_string_dialect() {
    let c = Case::new();
    let output = c.build(
        include_str!("../../examples/hello-world/hello.rt"),
        &[],
        None,
    );
    assert!(output.contains("hello"));
    assert!(!output.contains("skipped"));
}

#[test]
fn the_collection_proves_each_owner_in_a_minted_range() {
    let c = Case::new();
    c.build(
        include_str!("../../examples/collectible/collectible.rt"),
        &["--smt-dir", "proof"],
        None,
    );
    let model = fs::read_to_string(c.0.join("proof/model.rt")).unwrap();
    assert!(model.contains("claim_mint_range_1"));
    assert!(c.0.join("proof/mint_range.smt2").is_file());
    assert!(c.0.join("proof/royalty_info.smt2").is_file());
}

#[test]
fn a_self_transfer_that_loses_one_unit_fails_both_provers() {
    let c = Case::new();
    let source = r#"#![dialect(Rust)]
#![soroban]
#[persistent] static Balance:Table<Address,i128>;
#[contract] pub fn send(from:Address,to:Address,amount:i128)
    modifies { Balance[from], Balance[to] }
    ensures { from != to || Balance[from] == old(Balance[from]) }
{
    Balance.set(from, Balance.get_or(from,0) - amount);
    Balance.set(to, Balance.get_or(to,0) + amount - 1);
}"#;
    let error = c.build(source, &["--verbose"], Some("Verification failed"));
    assert!(error.contains("Rattle / AnTT could not prove"), "{error}");
    assert!(error.contains("claim_send_0"), "{error}");
    assert!(error.contains("from != to"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn granting_one_extra_vote_per_item_fails_both_provers() {
    let c = Case::new();
    let source = r#"#![dialect(Rust)]
#![soroban]
#[persistent] static Votes:Table<Address,u32>;
#[contract] pub fn vote(admin:Address,candidates:Vec<Address>)
    requires_auth { admin }
    modifies { for i in 0..candidates.len() { Votes[candidates[i]] } }
    ensures { for i in 0..candidates.len() { Votes[candidates[i]] == old(Votes[candidates[i]]) + 1 } }
{
    admin.require_auth();
    for i in 0..candidates.len() {
        let addr = candidates.get_unchecked(i);
        Votes.set(addr, Votes.get_or(addr,0) + 2);
    }
}"#;
    let error = c.build(source, &["--verbose"], Some("Verification failed"));
    assert!(error.contains("Rattle / AnTT could not prove"), "{error}");
    assert!(error.contains("each_claim_vote_0"), "{error}");
    assert!(error.contains("Iteration i"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn both_proof_passes_reject_a_write_disguised_as_a_lifetime_extension() {
    let c = Case::new();
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub struct Stale;
#[contractimpl]
impl Stale {
    pub fn renew(env: Env, account: Address)
        modifies { env.storage().temporary().extend_ttl(&account, 100, 200) }
    {
        env.storage().temporary().set(&account, &42u32);
    }
}"#;
    let error = c.build(source, &["--verbose"], Some("Verification failed"));
    assert!(error.contains("modifies"), "{error}");
    assert!(error.contains("frame_renew"), "{error}");
    assert!(error.contains("Rattle / AnTT could not prove"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn both_proofs_detect_an_unearned_opening_balance_inside_a_stored_option() {
    let c = Case::new();
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub struct Accounts;
#[contractimpl]
impl Accounts {
    pub fn credit(e: Env, user: Address, amount: i128)
        modifies { persistent[user] }
        ensures { persistent[user] == Some(old(persistent[user]).unwrap_or(0) + amount) }
    {
        let records = e.storage().persistent();
        let opening = if let Some(value) = records.get::<_, i128>(&user) {
            records.extend_ttl(&user, 100, 200);
            value
        } else {
            1i128
        };
        records.set(&user, &(opening + amount));
    }
}"#;
    let error = c.build(source, &["--verbose"], Some("Verification failed"));
    assert!(error.contains("ensures"), "{error}");
    assert!(error.contains("claim_credit_0"), "{error}");
    assert!(error.contains("Rattle / AnTT could not prove"), "{error}");
    assert!(!c.out().exists());
}

#[test]
fn named_condition_groups_build_and_replay_from_the_saved_source() {
    let c = Case::new();
    let input = include_str!("../../examples/verified-counter/counter.rt");
    let built = c.build(input, &["--smt-dir", "proof"], None);
    assert!(built.contains("read_count(COUNT)") && built.contains("read_count(GUARDED)"));
    let replayed = c.run(
        Command::new(CLI).args(["verify", "proof/spec.json", "out/test.wasm"]),
        None,
    );
    assert!(replayed.contains("read_count(COUNT)") && replayed.contains("read_count(GUARDED)"));
}

#[test]
fn a_failed_group_names_the_source_and_the_use_and_does_not_write_wasm() {
    let c = Case::new();
    let source = include_str!("../../examples/verified-counter/counter.rt").replace(
        "old(instance[key]).unwrap_or(0)",
        "old(instance[key]).unwrap_or(1)",
    );
    let rejected = c.build(&source, &[], Some("read_count(COUNT) applied on line 27"));
    assert!(
        rejected.contains("Line 13") && rejected.contains("✗ get"),
        "{rejected}"
    );
    assert!(!c.out().exists());
}

#[test]
fn proof_export_propagates_an_index_write_error_and_retries_in_a_fresh_directory() {
    let c = Case::new();
    let program = rattle_soroban::compile(
        r#"#![no_std]
            use soroban_sdk::{contract, contractimpl};
            #[contract] pub struct Read;
            #[contractimpl] impl Read {
                pub fn echo(n:u32)->u32 ensures { result == n } { n }
            }"#,
        true,
    )
    .unwrap();
    let checks = program.checks.unwrap();
    let blocked = c.0.join("queries.json");
    fs::create_dir(&blocked).unwrap();
    assert!(checks.verify_wasm(&program.wasm, Some(&c.0), None).is_err());
    assert!(blocked.is_dir());
    assert!(c.0.join("echo.smt2").is_file());
    assert!(c.0.join("spec.json").is_file());

    let retry = c.0.join("retry");
    checks
        .verify_wasm(&program.wasm, Some(&retry), None)
        .unwrap();
    let index: serde_json::Value =
        serde_json::from_slice(&fs::read(retry.join("queries.json")).unwrap()).unwrap();
    assert_eq!(
        index["wasm_sha256"],
        rattle_soroban::verifier::digest(&program.wasm)
    );
    assert_eq!(
        index["queries"]["echo.smt2"],
        rattle_soroban::verifier::digest(&fs::read(retry.join("echo.smt2")).unwrap())
    );
}
