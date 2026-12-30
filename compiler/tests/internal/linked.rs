//! Negative controls that keep all method proofs and Wasm bindings separate
//! from the additional claims a multi-contract execution has to discharge.
use super::*;

fn module(text: &str) -> Program {
    let m = crate::compile(text, true).unwrap();
    let mut p = super::super::super::prepared(&m.checks.unwrap().contracts).unwrap();
    backend::decode(&mut p, &m.wasm).unwrap();
    p
}

fn fixture() -> Modules {
    Modules {
        vault: module(include_str!("../../../examples/vault/vault.rt")),
        asset: module(include_str!("../../../examples/rwa/rwa.rt")),
        policy: module(include_str!("../../../examples/rwa/policy.rt")),
    }
}

#[test]
fn confirm_ordered_calls_and_event_bindings_in_the_lifted_world() {
    let mut all = fixture();
    let mut report = vec![];
    scenario::prove(&all, &mut report).unwrap();
    assert_eq!(report.len(), 10);
    for (role, name) in [
        (Policy, "Eligibility"),
        (Vault, "Deposit"),
        (Asset, "Transfer"),
        (Vault, "Withdraw"),
    ] {
        let change = |modules: &mut Modules| {
            let m = match role {
                Vault => &mut modules.vault,
                Asset => &mut modules.asset,
                Policy => &mut modules.policy,
            };
            m.defs.events.get_mut(name).unwrap().prefixes[0].push('_');
        };
        change(&mut all);
        let err = scenario::prove(&all, &mut vec![]).unwrap_err().to_string();
        assert!(err.contains("request") && err.contains(name), "{err}");
        let m = match role {
            Vault => &mut all.vault,
            Asset => &mut all.asset,
            Policy => &mut all.policy,
        };
        m.defs.events.get_mut(name).unwrap().prefixes[0].pop();
    }
}

#[test]
fn dynamic_targets_and_authorization_children_are_obligations() {
    let mut all = fixture();
    let asset = include_str!("../../../examples/rwa/rwa.rt");
    for (old, new, expected) in [
        (
            "Self::identity_verifier(env.clone())).verify_identity(&account)",
            "env.current_contract_address()).verify_identity(&account)",
            "all dynamic targets",
        ),
        (
            "from.require_auth();",
            "to.address().require_auth();",
            "Asset Host(\"require_auth\")",
        ),
    ] {
        assert!(asset.contains(old));
        all.asset = module(&asset.replacen(old, new, 1));
        let err = scenario::prove(&all, &mut vec![]).unwrap_err().to_string();
        assert!(err.contains(expected), "{err}");
    }
}

#[test]
fn a_retained_debit_violates_the_rollback_property() {
    let modules = fixture();
    let mut world = World {
        modules: &modules,
        journal: vec![],
        role: Vault,
        offset: 0,
        routes: vec![],
    };
    let bob = [Value::atom(Ty::Address, Int::from(5))];
    for amount in [20, 17] {
        world
            .seed(
                Vault,
                "Shares",
                &bob,
                Value::atom(Ty::I128, Int::from(amount)),
            )
            .unwrap();
    }
    // Deliberately submit a wrong host outcome. A test checking only
    // the failure code would miss this incorrectly retained debit.
    let wrong = world.rollback_checks(1, &boolean(true));
    assert!(wrong
        .iter()
        .any(|(label, claim)| label.contains("rollback of Vault")
            && claim.simplify().as_bool() == Some(false)));
    let rollback = world.rollback_checks(1, &boolean(false));
    assert!(rollback
        .iter()
        .all(|(_, claim)| claim.simplify().as_bool() == Some(true)));
}

fn invocation(p: &Modules) -> Execution<'_> {
    let mut x = Execution::new(&p.vault, &p.vault.methods[0], None, None);
    x.linked = Some(World {
        modules: p,
        journal: vec![],
        role: Vault,
        offset: 0,
        routes: vec![],
    });
    x
}

#[test]
fn require_durable_unambiguous_typed_seed_bindings() {
    let mut all = fixture();
    for (role, slot) in [(Asset, "Balance"), (Policy, "Permitted")] {
        let wire = all.key(role, slot).unwrap();
        let storage = match role {
            Asset => &mut all.asset,
            _ => &mut all.policy,
        };
        let original = storage.defs.storage[&wire].value.clone();
        storage.defs.storage.get_mut(&wire).unwrap().value = Ty::Address;
        let message = scenario::prove(&all, &mut vec![]).unwrap_err().to_string();
        assert!(
            message.contains(&format!("incompatible {slot} binding")),
            "{message}"
        );
        let storage = match role {
            Asset => &mut all.asset,
            _ => &mut all.policy,
        };
        storage.defs.storage.get_mut(&wire).unwrap().value = original;
    }
    let key = all.key(Vault, "Shares").unwrap();
    let mut slot = all.vault.defs.storage.remove(&key).unwrap();
    slot.layout = KeyLayout::Direct;
    all.vault.defs.storage.insert(key.clone(), slot.clone());
    assert!(all.key(Vault, "Shares").unwrap_err().contains("missing"));
    slot.layout = KeyLayout::Declared;
    all.vault.defs.storage.insert("Shares".into(), slot.clone());
    assert_eq!(all.key(Vault, "Shares").unwrap(), "Shares");
    slot.domain = 0;
    all.vault.defs.storage.insert("Shares".into(), slot);
    assert!(all.key(Vault, "Shares").unwrap_err().contains("temporary"));
}

#[test]
fn require_compatible_exports_arguments_and_return_types_on_each_edge() {
    let mut all = fixture();
    assert!(entry(&all.asset, "absent", &mut [])
        .err()
        .unwrap()
        .contains("missing"));
    assert!(entry(&all.asset, "balance", &mut [])
        .err()
        .unwrap()
        .contains("arity"));
    assert!(entry(&all.asset, "balance", &mut [Value::void()])
        .err()
        .unwrap()
        .contains("expected Address"));
    let failed = |p: &Modules, output, arg: Value, fallible| {
        let call = Invocation {
            method: Some("balance".into()),
            output,
            fallible,
        };
        invocation(p)
            .linked_call(&call, &[Asset.address(), arg], &boolean(true))
            .err()
            .expect("unverified edge")
    };
    assert!(failed(&all, Ty::I128, Vault.address(), true).contains("fallible"));
    assert!(failed(&all, Ty::U32, Vault.address(), false).contains("incompatible return"));
    let fake = Ty::Named("Local".into());
    all.asset.defs.functions.get_mut("balance").unwrap().args[0].1 = fake.clone();
    assert!(failed(&all, Ty::I128, Value::atom(fake, Int::from(2)), false).contains("record"));
    // Give the child an explicit error result. No caller may interpret
    // this as a successful balance reply.
    let sig = all.asset.defs.functions.get_mut("balance").unwrap();
    sig.args[0].1 = Ty::Error;
    sig.ret = Ty::Error;
    all.asset
        .methods
        .iter_mut()
        .find(|m| m.name == "balance")
        .unwrap()
        .code = vec![Step::Get(0)];
    assert!(
        failed(&all, Ty::Error, Value::atom(Ty::Error, Int::from(3)), false)
            .contains("linked result error")
    );
}

#[test]
fn do_not_accept_unsupported_event_schemas_or_untagged_argument_equality() {
    use trace::Action;
    let mut p = fixture();
    let event = p.vault.defs.events.remove("Deposit").unwrap();
    p.vault.defs.events.insert("Unlisted".into(), event);
    let bad = |op, action, actual: Vec<Value>, expected| {
        let mut x = invocation(&p);
        x.linked
            .as_mut()
            .unwrap()
            .record(0, &boolean(true), &op, &actual);
        let checks = trace::check(&mut x, 0, vec![(Vault, action, expected)]).unwrap();
        assert_eq!(
            checks[1].1.simplify().as_bool(),
            Some(false),
            "{}",
            checks[1].0
        );
    };
    bad(
        Op::Event("Unlisted".into()),
        Action::Event("Unlisted"),
        vec![],
        vec![],
    );
    bad(
        Op::Host("require_auth".into()),
        Action::Authorize,
        vec![Asset.address()],
        vec![],
    );
    bad(
        Op::Host("require_auth".into()),
        Action::Authorize,
        vec![Asset.address()],
        vec![Value::atom(Ty::I128, Asset.address().raw)],
    );
    let amount = Int::new_const("amount");
    assert!(
        scenario::endpoints(&[amount.lt(20_000_000)], &amount, "redeem")
            .unwrap_err()
            .to_string()
            .contains("unreachable redemption 20000000")
    );
}

#[test]
fn endpoint_collisions_cannot_publish_a_completed_link() {
    use crate::soroban::isolated::Case;
    let Case(ref dir) = Case::new();
    for name in ["asset", "policy", "vault"] {
        fs::create_dir(dir.join(name)).unwrap();
        fs::write(dir.join(name).join("receipt.json"), "{}").unwrap();
    }
    let step = archive::Transition {
        title: "redeem".into(),
        obligations: vec![],
        violation: vec![boolean(false)],
        endpoints: vec![(1, vec![boolean(true)]), (1, vec![boolean(true)])],
        committed: true,
    };
    assert!(archive::save(dir, "profile", vec![step], &[]).is_err());
    assert!(dir.join("transitions/step-01-1.json").exists());
    assert!(!dir.join("link.json").exists());
}

#[test]
fn linked_index_commits_the_endpoint_queries_and_all_three_receipt_digests() {
    use crate::soroban::isolated::Case;
    let Case(ref dir) = Case::new();
    for role in ["asset", "policy", "vault"] {
        fs::create_dir(dir.join(role)).unwrap();
        fs::write(dir.join(role).join("receipt.json"), role).unwrap();
    }
    let step = archive::Transition {
        title: "refund".into(),
        obligations: vec!["shares retained".into()],
        violation: vec![boolean(false)],
        endpoints: vec![(1, vec![boolean(true)]), (20_000_000, vec![boolean(true)])],
        committed: false,
    };
    archive::save(dir, "scope", vec![step], &["fixed participants".into()]).unwrap();
    let index: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("link.json")).unwrap()).unwrap();
    assert_eq!(index["manifest_sha256"], digest(b"scope"));
    assert_eq!(index["steps"][0]["committed"], false);
    assert_eq!(index["steps"][0]["obligations"][0], "shares retained");
    assert_eq!(index["scope"][0], "fixed participants");
    for role in ["asset", "policy", "vault"] {
        assert_eq!(index["receipts"][role], digest(role.as_bytes()));
    }
    let files = index["files"].as_object().unwrap();
    assert_eq!(files.len(), 3);
    for suffix in [".smt2", "-1.json", "-20000000.json"] {
        let entry = format!("transitions/step-01{suffix}");
        let data = fs::read(dir.join(&entry)).unwrap();
        assert_eq!(files[&entry], digest(&data));
    }
}
