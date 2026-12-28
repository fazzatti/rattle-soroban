//! A sequence number alone does not identify a standalone ledger. Fetch the
//! same historical header through each RPC after the timed capture is complete.
use crate::{identify, save, setup};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
};
use stellar_colibri::{RpcClient, wire};
use stellar_xdr::{LedgerHeaderHistoryEntry, Limits, WriteXdr};

async fn header(rpc: &RpcClient, sequence: u32) -> Result<Value> {
    let reply = rpc
        .request(
            "getLedgers",
            json!({"startLedger":sequence, "pagination":{"limit":1}}),
        )
        .await?;
    let row = &reply["ledgers"][0];
    let xdr = row["headerXdr"].as_str().context("missing ledger header")?;
    let entry: LedgerHeaderHistoryEntry = wire::from_base64(xdr)?;
    let hash = hex::encode(Sha256::digest(entry.header.to_xdr(Limits::none())?));
    ensure!(
        row["sequence"] == sequence
            && entry.header.ledger_seq == sequence
            && entry.header.ledger_version == 30
            && row["hash"] == hash
            && hex::encode(entry.hash.0) == hash,
        "invalid protocol 30 ledger {sequence}"
    );
    Ok(json!({"hash":hash, "sequence":sequence, "headerXdr":xdr}))
}

pub async fn confirm(dir: &Path, stock: &RpcClient, extra: &RpcClient) -> Result<()> {
    let mut sequences = BTreeSet::new();
    for line in fs::read_to_string(dir.join("responses.jsonl"))?.lines() {
        let row: Value = serde_json::from_str(line)?;
        let attempt = row["attempts"]
            .as_array()
            .and_then(|a| a.last())
            .context("missing attempt")?;
        let ledger = attempt["rust"]["latestLedger"]
            .as_u64()
            .context("missing ledger")?;
        sequences.insert(u32::try_from(ledger)?);
    }
    ensure!(!sequences.is_empty(), "no simulated ledgers");
    let mut headers = vec![];
    for seq in sequences {
        let (a, b) = tokio::try_join!(header(stock, seq), header(extra, seq))?;
        ensure!(a == b, "different histories at ledger {seq}");
        headers.push(json!({"stock":a,"preflight":b}));
    }
    save(dir, "ledgers.json", &json!(headers))
}

// Recover headers for an already completed capture while the same ledger is
// still available. This check cannot deploy, simulate or submit a transaction.
#[tokio::test]
#[ignore = "reads historical headers from both loopback RPCs"]
async fn confirm_existing() -> Result<()> {
    let dir = PathBuf::from(env::var("CAPTURE")?);
    let stock = setup::loopback(env::var("QUICKSTART_PORT")?.parse()?, false)?;
    let extra = setup::loopback(env::var("PREFLIGHT_PORT")?.parse()?, true)?;
    let network: Value = serde_json::from_slice(&fs::read(dir.join("network.json"))?)?;
    ensure!(
        identify(&stock).await?.1 == network["stockVersion"]
            && identify(&extra).await?.1 == network["version"],
        "captured RPC builds do not match"
    );
    confirm(&dir, &stock, &extra).await
}
