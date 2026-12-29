//! A deliberately narrow Testnet experiment. Only the ten functions in plan.rs
//! can be submitted. The Stellar CLI owns the two dedicated signing aliases.
mod plan;

use anyhow::{Context, Result, bail, ensure};
use plan::{Call, OWNER, SPENDER, Trial};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use stellar_colibri::{
    Assembly, Client, ContractCall, NetworkConfig, RpcClient, TransactionBuilder, TransactionFee,
    signer::transaction_hash, simulate_transaction, wire,
};
use stellar_xdr::{
    ContractExecutable, MuxedAccount, OperationBody, SorobanCredentials, TransactionEnvelope,
    TransactionMeta,
};
use tokio::time::sleep;

const PASS: &str = "Test SDF Network ; September 2015";
const RPC: &str = "https://soroban-testnet.stellar.org";
// Both sides bid the same maximum. Report the actual inclusion charge from
// the applied result separately from the contract's resource fee.
const BASE_FEE: u64 = 10_000;
const FEE_CAP: u32 = 5_000_000;

fn read(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(
        &fs::read(path).with_context(|| path.display().to_string())?,
    )?)
}

// An exclusive claim must land on disk *before* broadcasting. Never generate
// a second transaction for a claimed call, even if the HTTP response was lost.
fn save(path: &Path, data: &Value) -> Result<()> {
    let mut f = fs::File::create_new(path)?;
    serde_json::to_writer(&mut f, data)?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    Ok(())
}

fn cli() -> Result<Command> {
    let mut cmd = Command::new(env::var_os("STELLAR_CLI").context("set STELLAR_CLI")?);
    cmd.args(["--no-cache", "--quiet", "--config-dir"])
        .arg(PathBuf::from(env::var_os("HOME").context("HOME")?).join(".config/stellar"));
    Ok(cmd)
}

fn sign(unsigned: &TransactionEnvelope, alias: &str) -> Result<TransactionEnvelope> {
    ensure!(matches!(alias, OWNER | SPENDER), "unknown Testnet alias");
    let mut child = cli()?
        .args([
            "tx",
            "sign",
            "--sign-with-key",
            alias,
            "--rpc-url",
            RPC,
            "--network-passphrase",
            PASS,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    writeln!(
        child.stdin.take().context("signing input")?,
        "{}",
        wire::base64(unsigned)?
    )?;
    let reply = child.wait_with_output()?;
    ensure!(reply.status.success(), "Stellar CLI signing failed");
    let signed: TransactionEnvelope =
        wire::from_base64(std::str::from_utf8(&reply.stdout)?.trim())?;
    match (unsigned, &signed) {
        (TransactionEnvelope::Tx(before), TransactionEnvelope::Tx(after)) => {
            ensure!(
                before.tx == after.tx
                    && before.signatures.is_empty()
                    && after.signatures.len() == 1,
                "expected one signature on the unmodified transaction"
            );
        }
        _ => bail!("unexpected envelope type"),
    }
    Ok(signed)
}

fn invocation(call: &Call) -> Result<ContractCall> {
    Ok(ContractCall {
        contract_id: call.contract.clone(),
        function: call
            .method
            .try_into()
            .map_err(|()| anyhow::anyhow!("invalid symbol"))?,
        args: call.args.clone().try_into()?,
        auth: Default::default(),
        source: None,
    })
}

async fn prepare(call: &Call, rpc: &RpcClient) -> Result<TransactionEnvelope> {
    let op = invocation(call)?;
    let draft = TransactionBuilder::new(call.account.clone())
        .fee(TransactionFee::Base(BASE_FEE))
        .timeout(120)
        .operation(op.operation())
        .build_with(rpc)
        .await?;
    let preview = simulate_transaction(&draft, rpc).await?;
    ensure!(
        !preview.needs_restore() && preview.return_value() == Some(&call.expected),
        "preflight diverged from the independent balance/allowance model"
    );
    ensure!(
        preview.auth().len() == usize::from(call.authorized)
            && preview
                .auth()
                .iter()
                .all(|entry| matches!(entry.credentials, SorobanCredentials::SourceAccount)),
        "expected only the specified source-account authorization"
    );
    let assembled = Assembly {
        resource_fee: Some(preview.min_resource_fee),
        data: Some(preview.transaction_data),
        ..Default::default()
    }
    .with_auth(preview.result.context("no simulation result")?.auth)?
    .assemble(&draft)?;
    let TransactionEnvelope::Tx(tx) = &assembled else {
        bail!("expected a v1 transaction")
    };
    ensure!(
        tx.tx.fee <= FEE_CAP && tx.tx.operations.len() == 1,
        "fee or operation limit"
    );
    Ok(assembled)
}

fn validate(call: &Call, hash: &str, receipt: &Value) -> Result<TransactionEnvelope> {
    ensure!(
        receipt["status"] == "SUCCESS" && receipt["txHash"] == hash && receipt["feeBump"] == false,
        "expected successful Testnet receipt for {hash}"
    );
    let tx: TransactionEnvelope =
        wire::from_base64(receipt["envelopeXdr"].as_str().context("envelope")?)?;
    ensure!(
        hex::encode(transaction_hash(&tx, PASS)?) == hash,
        "Testnet envelope hash mismatch"
    );
    let TransactionMeta::V4(meta) =
        wire::from_base64(receipt["resultMetaXdr"].as_str().context("meta")?)?
    else {
        bail!("expected v4 transaction meta")
    };
    ensure!(
        meta.soroban_meta.and_then(|m| m.return_value).as_ref() == Some(&call.expected),
        "unexpected applied result"
    );
    ensure!(
        !meta.diagnostic_events.is_empty()
            || receipt["diagnosticEventsXdr"]
                .as_array()
                .is_some_and(|a| !a.is_empty()),
        "no applied diagnostics returned"
    );
    Ok(tx)
}

async fn poll(rpc: &RpcClient, hash: &str) -> Result<Value> {
    for n in 0..90 {
        if n > 0 {
            sleep(Duration::from_millis(1200)).await;
        }
        match rpc.request("getTransaction", json!({"hash":hash})).await {
            Ok(v) if v["status"] == "NOT_FOUND" => continue,
            Ok(v) => return Ok(v),
            Err(e) if n < 89 => eprintln!("retry receipt {} ({})", hash, e.code),
            Err(e) => return Err(e.into()),
        }
    }
    bail!("unresolved {hash}. Reconcile the recorded hash before any new submission")
}

fn claimed_hash(path: &Path, call: &Call) -> Result<String> {
    let pending = read(path)?;
    ensure!(
        pending["call"] == call.info()?,
        "changed inputs for {}",
        call.slug()
    );
    Ok(pending["hash"]
        .as_str()
        .context("invalid claim")?
        .to_owned())
}

// Readback may only inspect a fully applied candidate workload. Never call
// execute() here: a missing candidate receipt must not trigger a submission.
fn completed_candidate(dir: &Path, cfg: &Value) -> Result<()> {
    let mut hashes = std::collections::BTreeSet::new();
    for call in plan::build(cfg, Trial::Candidate)?.calls {
        let name = format!("{}.json", call.slug());
        let hash = claimed_hash(&dir.join("claims").join(&name), &call)?;
        let receipt = read(&dir.join("receipts").join(name))?;
        let TransactionEnvelope::Tx(tx) = validate(&call, &hash, &receipt)? else {
            bail!("expected a candidate v1 transaction")
        };
        let [op] = tx.tx.operations.as_slice() else {
            bail!("expected one candidate operation")
        };
        let OperationBody::InvokeHostFunction(host) = &op.body else {
            bail!("expected a candidate invocation")
        };
        let mut expected = invocation(&call)?;
        expected.auth = host.auth.clone();
        ensure!(
            hashes.insert(hash)
                && tx.signatures.len() == 1
                && tx.tx.fee <= FEE_CAP
                && tx.tx.source_account == MuxedAccount::from(call.account.clone())
                && host.auth.len() == usize::from(call.authorized)
                && host
                    .auth
                    .iter()
                    .all(|a| matches!(a.credentials, SorobanCredentials::SourceAccount))
                && op == &expected.operation(),
            "unexpected candidate transaction for {}",
            call.slug()
        );
    }
    Ok(())
}

async fn execute(dir: &Path, call: &Call, rpc: &RpcClient) -> Result<Value> {
    let slug = format!("{}.json", call.slug());
    let path = dir.join("receipts").join(&slug);
    let claim = dir.join("claims").join(&slug);
    let hash = if claim.exists() {
        claimed_hash(&claim, call)?
    } else {
        ensure!(!path.exists(), "receipt without claim");
        let info = call.info()?;
        let unsigned = prepare(call, rpc).await?;
        let signed = sign(&unsigned, call.key)?;
        let hash = hex::encode(transaction_hash(&signed, PASS)?);
        let xdr = wire::base64(&signed)?;
        save(&claim, &json!({"hash":hash,"call":info}))?;
        match rpc
            .request("sendTransaction", json!({"transaction":xdr}))
            .await
        {
            Ok(ack) => {
                ensure!(ack["hash"] == hash, "unexpected submission hash");
                ensure!(
                    ack["status"] == "PENDING" || ack["status"] == "DUPLICATE",
                    "submission {} returned {}. Reconcile before retry",
                    hash,
                    ack["status"]
                );
            }
            Err(e) => eprintln!(
                "submission {} uncertain ({}), looking up original hash",
                hash, e.code
            ),
        }
        hash
    };
    let receipt = if path.exists() {
        read(&path)?
    } else {
        let r = poll(rpc, &hash).await?;
        save(&path, &r)?;
        r
    };
    validate(call, &hash, &receipt)?;
    Ok(receipt)
}

fn mode(flag: &str) -> Result<(Trial, bool)> {
    Ok(match flag {
        "--plan" => (Trial::Paired, false),
        "--submit-testnet" => (Trial::Paired, true),
        "--submit-candidate" => (Trial::Candidate, true),
        "--plan-readback" => (Trial::Readback, false),
        "--submit-readback" => (Trial::Readback, true),
        _ => bail!(
            "expected --plan, --submit-testnet, --submit-candidate, --plan-readback or --submit-readback"
        ),
    })
}

fn claim_scope(dir: &Path, cfg: &Value, trial: Trial) -> Result<PathBuf> {
    let candidate = trial != Trial::Paired;
    let scope = dir.join("claims/scope");
    let expected = json!(if candidate { "candidate" } else { "paired" });
    if candidate {
        // Original paired captures predate the scope marker.
        for folder in ["claims", "receipts"] {
            for entry in fs::read_dir(dir.join(folder))? {
                ensure!(
                    !entry?.file_name().to_string_lossy().ends_with("-rust.json"),
                    "candidate mode refuses a paired capture"
                );
            }
        }
    }
    if scope.try_exists()? {
        ensure!(
            read(&scope)? == expected,
            "capture belongs to another workload"
        );
    } else {
        ensure!(trial != Trial::Readback, "missing candidate capture");
        save(&scope, &expected)?;
    }
    if trial == Trial::Readback {
        completed_candidate(dir, cfg)?;
        return Ok(dir.join("readback"));
    }
    Ok(dir.to_path_buf())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let dir = PathBuf::from(args.next().context("expected capture directory")?);
    let flag = args.next().context("expected plan or submission mode")?;
    let (trial, submit) = mode(flag.to_str().context("invalid mode")?)?;
    ensure!(args.next().is_none(), "expected exactly one mode");
    let cfg = read(&dir.join("settings.json"))?;
    let plan::Plan { calls, instances } = plan::build(&cfg, trial)?;
    if !submit {
        for call in calls {
            println!("{}", call.info()?);
        }
        return Ok(());
    }
    for (alias, field) in [(OWNER, "owner"), (SPENDER, "spender")] {
        let address = cli()?.args(["keys", "address", alias]).output()?;
        ensure!(
            address.status.success() && cfg[field] == std::str::from_utf8(&address.stdout)?.trim(),
            "Testnet signing alias mismatch"
        );
    }
    let client = Client::new(NetworkConfig::testnet())?;
    let rpc = client.rpc();
    let network = rpc.network().await?;
    ensure!(
        network.passphrase == PASS && client.passphrase() == PASS && network.protocol_version == 30,
        "requires Stellar Testnet protocol 30"
    );
    let latest = rpc.latest_ledger().await?;
    let expiry = cfg["expiry"].as_u64().context("expiry")?;
    ensure!(
        expiry > u64::from(latest.sequence) + 2_000
            && expiry <= u64::from(latest.sequence) + 120_000,
        "invalid comparison approval lifetime"
    );
    for (side, contract) in instances {
        let data = client.ledger_entries().contract_instance(&contract).await?;
        let ContractExecutable::Wasm(hash) = &data.instance()?.executable else {
            bail!("expected Wasm")
        };
        ensure!(
            cfg["hashes"][side] == hex::encode(hash.0),
            "deployed code hash mismatch"
        );
    }
    fs::create_dir_all(dir.join("claims"))?;
    fs::create_dir_all(dir.join("receipts"))?;
    let dir = claim_scope(&dir, &cfg, trial)?;
    if trial == Trial::Readback {
        fs::create_dir_all(dir.join("claims"))?;
        fs::create_dir_all(dir.join("receipts"))?;
    }
    for (i, call) in calls.iter().enumerate() {
        let receipt = execute(&dir, call, rpc)
            .await
            .with_context(|| call.slug())?;
        println!(
            "{:03}/{} {} ledger={} hash={}",
            i + 1,
            calls.len(),
            call.slug(),
            receipt["ledger"],
            receipt["txHash"]
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn submission_needs_an_explicit_workload_flag() -> Result<()> {
        assert_eq!(mode("--plan")?, (Trial::Paired, false));
        assert_eq!(mode("--plan-readback")?, (Trial::Readback, false));
        assert_eq!(mode("--submit-testnet")?, (Trial::Paired, true));
        assert_eq!(mode("--submit-candidate")?, (Trial::Candidate, true));
        assert_eq!(mode("--submit-readback")?, (Trial::Readback, true));
        assert!(mode("--submit").is_err());
        assert!(mode("--submit-candidate --submit-testnet").is_err());
        Ok(())
    }
}
