//! Ten balanced rounds. The plan is built here, never supplied as arbitrary
//! transaction XDR or as instructions from an external service.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use stellar_colibri::{values, wire};
use stellar_xdr::{AccountId, ContractId, MuxedEd25519Account, PublicKey, ScAddress, ScVal};

pub const OWNER: &str = "rattle-sep41-owner";
pub const SPENDER: &str = "rattle-sep41-spender";

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum Trial {
    Paired,
    Candidate,
    Readback,
}

pub struct Plan {
    pub calls: Vec<Call>,
    pub instances: Vec<(&'static str, ContractId)>,
}

#[derive(Clone)]
pub struct Call {
    pub side: &'static str,
    pub round: u32,
    pub contract: ContractId,
    pub method: &'static str,
    pub account: AccountId,
    pub key: &'static str,
    pub args: Vec<ScVal>,
    pub expected: ScVal,
    pub authorized: bool,
}

impl Call {
    pub fn slug(&self) -> String {
        format!("{:02}-{}-{}", self.round, self.method, self.side)
    }

    pub fn info(&self) -> Result<Value> {
        let args = self
            .args
            .iter()
            .map(|arg| {
                Ok(match arg {
                    ScVal::Address(a) => a.to_string(),
                    ScVal::U32(n) => n.to_string(),
                    ScVal::I128(_) => i128::try_from(arg.clone())
                        .map_err(|()| anyhow::anyhow!("invalid i128 amount"))?
                        .to_string(),
                    _ => bail!("unexpected plan argument"),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(
            json!({"side":self.side,"round":self.round,"contract":self.contract.to_string(),
            "method":self.method,"signer":self.account.to_string(),"args":args,
            "expected":wire::base64(&self.expected)?}),
        )
    }
}

pub fn calls(cfg: &Value) -> Result<Vec<Call>> {
    let field = |name: &str| {
        cfg[name]
            .as_str()
            .with_context(|| format!("missing {name}"))
    };
    let owner: AccountId = field("owner")?.parse()?;
    let spender: AccountId = field("spender")?.parse()?;
    let recipient: AccountId = field("recipient")?.parse()?;
    ensure!(
        owner != recipient && owner != spender && spender != recipient,
        "use distinct roles"
    );
    let rust: ContractId = field("rust")?.parse()?;
    let rattle: ContractId = field("rattle")?.parse()?;
    ensure!(rust != rattle, "expected two different contracts");
    let expiry: u32 = cfg["expiry"]
        .as_u64()
        .context("expiry ledger")?
        .try_into()?;
    let from = ScVal::Address(ScAddress::Account(owner.clone()));
    let delegate = ScVal::Address(ScAddress::Account(spender.clone()));
    let to = ScVal::Address(ScAddress::Account(recipient.clone()));
    let PublicKey::PublicKeyTypeEd25519(key) = recipient.0;
    let mut plan = Vec::new();
    let mut balance: i128 = 1_000_000_000_000;
    for round in 1..=10_u32 {
        let r = i128::from(round);
        let direct = 10_000_000 + r;
        let delegated = 5_000_000 + r;
        let burn = 2_000_000 + r;
        let burn_from = 1_000_000 + r;
        let approval = 50_000_000 + r;
        // Two plain and two muxed in each four consecutive rounds, with
        // both implementations leading each form. Credit the same account.
        let destination = if matches!(round % 4, 0 | 1) {
            to.clone()
        } else {
            ScVal::Address(ScAddress::MuxedAccount(MuxedEd25519Account {
                id: 4100 + u64::from(round),
                ed25519: key.clone(),
            }))
        };
        let mut sides = [("rust", &rust), ("rattle", &rattle)];
        if round % 2 == 0 {
            sides.reverse();
        }
        let mut pair = |method, args: Vec<ScVal>, expected: ScVal, authorized: bool| {
            let (account, key) = if matches!(method, "transfer_from" | "burn_from") {
                (&spender, SPENDER)
            } else {
                (&owner, OWNER)
            };
            for (side, contract) in sides {
                plan.push(Call {
                    side,
                    round,
                    contract: contract.clone(),
                    method,
                    account: account.clone(),
                    key,
                    args: args.clone(),
                    expected: expected.clone(),
                    authorized,
                });
            }
        };
        pair("balance", vec![from.clone()], balance.into(), false);
        pair(
            "approve",
            vec![
                from.clone(),
                delegate.clone(),
                approval.into(),
                ScVal::U32(expiry),
            ],
            ScVal::Void,
            true,
        );
        pair(
            "allowance",
            vec![from.clone(), delegate.clone()],
            approval.into(),
            false,
        );
        pair(
            "transfer",
            vec![from.clone(), destination, direct.into()],
            ScVal::Void,
            true,
        );
        pair(
            "transfer_from",
            vec![delegate.clone(), from.clone(), to.clone(), delegated.into()],
            ScVal::Void,
            true,
        );
        pair("burn", vec![from.clone(), burn.into()], ScVal::Void, true);
        pair(
            "burn_from",
            vec![delegate.clone(), from.clone(), burn_from.into()],
            ScVal::Void,
            true,
        );
        pair("decimals", vec![], ScVal::U32(7), false);
        pair("name", vec![], values::string("SEP-41 Test Units")?, false);
        pair("symbol", vec![], values::string("TST41")?, false);
        balance -= direct + delegated + burn + burn_from;
    }
    Ok(plan)
}

pub fn build(cfg: &Value, trial: Trial) -> Result<Plan> {
    ensure!(
        cfg.get("baseline").is_none() && cfg["hashes"].get("baseline").is_none(),
        "use only Rust and the latest Rattle build"
    );
    // Start with the original workload, including its independent balance model.
    // Check both original instance slots even when only one side will execute.
    let mut calls = calls(cfg)?;
    let instances: Vec<_> = calls[..2]
        .iter()
        .map(|c| (c.side, c.contract.clone()))
        .collect();
    if trial == Trial::Paired {
        return Ok(Plan { calls, instances });
    }
    for (i, (side, id)) in instances.iter().enumerate() {
        let hash = cfg["hashes"][*side].as_str().context("missing code hash")?;
        ensure!(
            hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "invalid {side} code hash"
        );
        ensure!(
            instances[..i]
                .iter()
                .all(|(prev, other)| other != id && cfg["hashes"][*prev] != hash),
            "comparison requires distinct instances and Wasm hashes"
        );
    }
    calls.retain(|c| c.side == "rattle");
    ensure!(calls.len() == 100, "unexpected candidate workload");
    if trial == Trial::Readback {
        let allowance = calls
            .iter()
            .find(|c| c.method == "allowance")
            .context("missing allowance query")?
            .clone();
        calls.clear();
        // Final approval 50,000,010 less delegated transfer 5,000,010 and burn 1,000,010.
        let mut order = instances.clone();
        for round in 1..=10 {
            for &(side, ref contract) in &order {
                calls.push(Call {
                    side,
                    round,
                    contract: contract.clone(),
                    expected: ScVal::from(43_999_990_i128),
                    ..allowance.clone()
                });
            }
            order.rotate_left(1);
        }
    }
    Ok(Plan { calls, instances })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_xdr::{Hash, Uint256};

    fn comparison() -> Value {
        let account = |i| AccountId(PublicKey::PublicKeyTypeEd25519(Uint256([i; 32]))).to_string();
        let contract = |i| ContractId(Hash([i; 32])).to_string();
        json!({
            "owner": account(1), "spender": account(2), "recipient": account(3),
            "rust": contract(4), "rattle": contract(6),
            "expiry": 6_610_123, "hashes": {
                "rust": "ab".repeat(32), "rattle": "ef".repeat(32)
            }
        })
    }

    #[test]
    fn candidate_keeps_exactly_the_original_direct_calls_and_signers() -> Result<()> {
        let cfg = comparison();
        let paired = build(&cfg, Trial::Paired)?;
        assert_eq!(paired.calls.len(), 200);
        let candidate = build(&cfg, Trial::Candidate)?;
        assert_eq!(candidate.instances, paired.instances);
        assert_eq!(candidate.calls.len(), 100);
        for (pair, call) in paired.calls.chunks_exact(2).zip(&candidate.calls) {
            let original = pair.iter().find(|c| c.side == "rattle").unwrap();
            assert_eq!(call.info()?, original.info()?);
            assert_eq!(
                (call.key, call.authorized),
                (original.key, original.authorized)
            );
            assert_eq!(cfg["rattle"], call.contract.to_string());
        }
        for trial in [Trial::Paired, Trial::Candidate, Trial::Readback] {
            let mut extra = comparison();
            extra["baseline"] = json!("stale");
            assert!(build(&extra, trial).is_err());
            let mut extra = comparison();
            extra["hashes"]["baseline"] = json!("cd".repeat(32));
            assert!(build(&extra, trial).is_err());
        }
        Ok(())
    }

    #[test]
    fn readback_rotates_distinct_owner_queries_at_the_final_allowance() -> Result<()> {
        let cfg = comparison();
        let readback = build(&cfg, Trial::Readback)?;
        assert_eq!(readback.instances.len(), 2);
        assert_eq!(readback.calls.len(), 20);
        let order = ["rust", "rattle"];
        for (r, group) in readback.calls.chunks_exact(2).enumerate() {
            for (i, c) in group.iter().enumerate() {
                let side = order[(r + i) % 2];
                let info = c.info()?;
                assert_eq!(c.round as usize, r + 1);
                assert_eq!(
                    (c.side, c.method, c.key, c.authorized),
                    (side, "allowance", OWNER, false)
                );
                assert_eq!(info["contract"], cfg[side]);
                assert_eq!(info["signer"], cfg["owner"]);
                assert_eq!(info["args"], json!([cfg["owner"], cfg["spender"]]));
                assert_eq!(
                    c.expected,
                    ScVal::from(50_000_010_i128 - 5_000_010 - 1_000_010)
                );
            }
        }
        Ok(())
    }

    #[test]
    fn comparison_rejects_missing_or_duplicate_targets_and_code() {
        for side in ["rust", "rattle"] {
            for trial in [Trial::Candidate, Trial::Readback] {
                let mut cfg = comparison();
                cfg["hashes"][side] = json!("malformed");
                assert!(build(&cfg, trial).is_err());
                cfg["hashes"].as_object_mut().unwrap().remove(side);
                assert!(build(&cfg, trial).is_err());
                let other = if side == "rattle" { "rust" } else { "rattle" };
                let mut cfg = comparison();
                cfg["hashes"][side] = cfg["hashes"][other].clone();
                assert!(build(&cfg, trial).is_err());
                let mut cfg = comparison();
                cfg[side] = cfg[other].clone();
                assert!(build(&cfg, trial).is_err());
                cfg.as_object_mut().unwrap().remove(side);
                assert!(build(&cfg, trial).is_err());
            }
        }
    }

    #[test]
    fn workload_is_paired_and_covers_both_payment_forms() -> Result<()> {
        let account = |i| AccountId(PublicKey::PublicKeyTypeEd25519(Uint256([i; 32]))).to_string();
        let cfg = json!({"rust":ContractId(Hash([1;32])).to_string(),
            "rattle":ContractId(Hash([2;32])).to_string(),"owner":account(3),
            "spender":account(4),"recipient":account(5),"expiry":100_000});
        let plan = calls(&cfg)?;
        assert_eq!(plan.len(), 200);
        let mut muxed = 0;
        for pair in plan.chunks_exact(2) {
            let [a, b] = pair else { unreachable!() };
            assert_ne!(a.contract, b.contract);
            assert_eq!(a.side == "rust", a.round % 2 == 1);
            assert_eq!(
                (&a.args, &a.account, &a.expected, a.method),
                (&b.args, &b.account, &b.expected, b.method)
            );
            muxed += usize::from(
                a.method == "transfer" && a.info()?["args"][1].as_str().unwrap().starts_with('M'),
            );
        }
        assert_eq!(muxed, 5);
        assert_eq!(
            plan[180].expected,
            ScVal::from(1_000_000_000_000_i128 - 9 * 18_000_000 - 4 * 45)
        );
        Ok(())
    }
}
