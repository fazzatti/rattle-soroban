//! Only public account data reaches this path. Every host call here is an
//! unsigned simulateTransaction. Keep raw errors and all four replies.
use crate::inputs::Call;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::time::Duration;
use stellar_colibri::{
    ContractCall, RpcClient, TransactionBuilder, TransactionFee, processes::parse_simulation, wire,
};
use stellar_xdr::{AccountId, ContractId};
use tokio::time::sleep;

pub struct Source {
    pub account: AccountId,
    pub sequence: i64,
}

fn draft(source: &Source, id: ContractId, call: &Call) -> Result<String> {
    // Preserve the exact protocol values in the frozen fixture, including
    // address forms outside the high-level contract convenience API.
    let instruction = ContractCall {
        contract_id: id,
        function: call
            .method
            .as_str()
            .try_into()
            .map_err(|()| anyhow::anyhow!("invalid method symbol {}", call.method))?,
        args: call.args.clone().try_into()?,
        auth: Default::default(),
        source: None,
    };
    let tx = TransactionBuilder::new(source.account.clone())
        .sequence(source.sequence)
        .fee(TransactionFee::Base(100))
        .timeout(0)
        .operation(instruction.operation())
        .build_at(0)?;
    Ok(wire::base64(&tx)?)
}

fn meter(value: &Value) -> Result<u32> {
    let s = value.as_str().context("expected a decimal RPC counter")?;
    ensure!(s.bytes().all(|b| b.is_ascii_digit()), "bad RPC counter");
    Ok(s.parse()?)
}

pub fn validate_meters(
    raw: &Value,
    expected: bool,
    instructions: u32,
    memory_limit: u32,
) -> Result<()> {
    let Some(m) = raw.get("preflightMetrics") else {
        ensure!(
            !expected,
            "missing preflightMetrics on instrumented endpoint"
        );
        return Ok(());
    };
    ensure!(expected, "unexpected extension on stock RPC");
    ensure!(
        m.as_object().is_some_and(|o| o.len() == 2),
        "unexpected preflight schema"
    );
    ensure!(
        meter(&m["cpuInstructions"])? <= instructions,
        "metered CPU exceeds declared budget"
    );
    ensure!(
        meter(&m["memoryBytes"])? <= memory_limit,
        "metered memory exceeds the network limit"
    );
    Ok(())
}

async fn request(rpc: &RpcClient, tx: &str) -> Result<Value> {
    // Use the raw Colibri request so an expected contract failure also has
    // an auditable RPC result. Decode successful replies through the SDK.
    Ok(rpc
        .request("simulateTransaction", json!({"transaction":tx}))
        .await?)
}

fn validate(raw: &Value, measured: bool, memory_limit: u32) -> Result<()> {
    ensure!(
        raw["latestLedger"].as_u64().is_some_and(|n| n > 0),
        "missing ledger"
    );
    if raw["error"].is_string() {
        ensure!(
            raw.get("preflightMetrics").is_none(),
            "failed call has meters"
        );
    } else {
        let simulation = parse_simulation(raw.clone())?;
        ensure!(!simulation.needs_restore(), "unexpected archived state");
        validate_meters(
            &simulation.raw,
            measured,
            simulation.transaction_data.resources.instructions,
            memory_limit,
        )?;
    }
    Ok(())
}

pub struct Servers {
    pub stock: RpcClient,
    pub extra: Option<RpcClient>,
    pub memory_limit: u32,
}

impl Servers {
    async fn compare(&self, tx: &str) -> Result<(Value, Option<Value>)> {
        if let Some(extra) = &self.extra {
            let (stock, measured) = tokio::try_join!(request(&self.stock, tx), request(extra, tx))?;
            Ok((measured, Some(stock)))
        } else {
            Ok((request(&self.stock, tx).await?, None))
        }
    }

    pub async fn capture(&self, source: &Source, pair: &Value, call: &Call) -> Result<Value> {
        let build = |side: &str| -> Result<String> {
            draft(
                source,
                pair[side]["id"]
                    .as_str()
                    .context("missing deployment")?
                    .parse()?,
                call,
            )
        };
        let rust = build("rust")?;
        let rattle = build("rattle")?;
        let mut attempts = vec![];
        // Independent captive cores can temporarily be one ledger apart.
        // A comparison always uses one complete, simultaneous group of replies.
        for i in 0..12 {
            let group = tokio::try_join!(self.compare(&rust), self.compare(&rattle));
            match group {
                Ok(((a, sa), (b, sb))) => {
                    let shared = a["latestLedger"] == b["latestLedger"]
                        && sa
                            .iter()
                            .chain(&sb)
                            .all(|s| s["latestLedger"] == a["latestLedger"]);
                    let mut row = json!({"rust":a,"rattle":b});
                    if let (Some(sa), Some(sb)) = (sa, sb) {
                        row["stock"] = json!({"rust":sa,"rattle":sb});
                    }
                    if shared {
                        for side in ["rust", "rattle"] {
                            validate(&row[side], self.extra.is_some(), self.memory_limit)?;
                            if self.extra.is_some() {
                                validate(&row["stock"][side], false, self.memory_limit)?;
                            }
                        }
                        attempts.push(row);
                        break;
                    }
                    attempts.push(json!({"otherLedgers":row}));
                }
                Err(e) => attempts
                    .push(json!({"error":e.to_string().chars().take(240).collect::<String>()})),
            }
            sleep(Duration::from_millis(120 + 35 * i)).await;
        }
        ensure!(
            attempts.last().is_some_and(|a| a.get("rust").is_some()),
            "no complete same-ledger capture for {}.{} after {} attempts",
            call.guest,
            call.method,
            attempts.len()
        );
        Ok(
            json!({"guest":call.guest,"method":call.method,"request":call.request,
            "envelopes":{"rust":rust,"rattle":rattle},"attempts":attempts}),
        )
    }
}

#[test]
fn memory_is_measured_never_inferred_from_a_limit_or_io() {
    let good = json!({"preflightMetrics":{"cpuInstructions":"30","memoryBytes":"4"}});
    assert!(validate_meters(&good, true, 100, 40).is_ok());
    assert!(validate_meters(&good, false, 100, 40).is_err());
    assert!(validate_meters(&good, true, 29, 40).is_err());
    assert!(validate_meters(&good, true, 100, 3).is_err());
    let none = json!({"memoryLimit":40,"diskReadBytes":4,"writeBytes":0});
    assert!(validate_meters(&none, false, 100, 40).is_ok());
    assert!(validate_meters(&none, true, 100, 40).is_err());
    for bad in [
        json!({}),
        json!({"cpuInstructions":"1"}),
        json!({"cpuInstructions":"1","memoryBytes":-1}),
        json!({"cpuInstructions":"1","memoryBytes":"-1"}),
        json!({"cpuInstructions":"1","memoryBytes":"4294967296"}),
    ] {
        assert!(validate_meters(&json!({"preflightMetrics":bad}), true, 100, 40).is_err());
    }
}
