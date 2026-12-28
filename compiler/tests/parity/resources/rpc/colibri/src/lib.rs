//! Off-chain tests. The ignored network test has no public network target.
#![cfg(test)]

mod inputs;
mod ledgers;
mod metrics;
mod setup;
mod simulate;

use anyhow::{Context, Result, ensure};
use futures::{StreamExt, stream};
use inputs::{Inputs, Pair, Program};
use serde_json::{Value, json};
use simulate::{Servers, Source};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};
use stellar_colibri::{RpcClient, resources::get_network_resource_settings, wire};
use stellar_xdr::DiagnosticEvent;

const PASS: &str = "Standalone Network ; February 2017";
const REVISION: &str = "6b6ec60c8bde5a93984b6290065d3882d384b25d";

fn save(dir: &Path, name: &str, v: &Value) -> Result<()> {
    let mut file = fs::File::create_new(dir.join(name))?;
    serde_json::to_writer_pretty(&file, v)?;
    writeln!(file)?;
    Ok(())
}

fn append(out: &mut fs::File, value: &Value) -> Result<()> {
    serde_json::to_writer(&*out, value)?;
    writeln!(out)?;
    Ok(())
}

async fn identify(rpc: &RpcClient) -> Result<(Value, Value)> {
    let network = rpc.request("getNetwork", json!({})).await?;
    let version = rpc.request("getVersionInfo", json!({})).await?;
    ensure!(
        network["passphrase"] == PASS
            && network["protocolVersion"] == 30
            && version["protocolVersion"] == 30,
        "not a standalone protocol 30 ledger"
    );
    Ok((network, version))
}

async fn open(port: u16, extra_port: Option<u16>, input: &Inputs, dir: &Path) -> Result<Servers> {
    let stock = setup::loopback(port, false)?;
    let (network, version) = identify(&stock).await?;
    let settings = get_network_resource_settings(&stock).await?;
    ensure!(
        settings.limits.instructions >= 100_000_000 && settings.limits.memory_bytes > 0,
        "wait for the local resource settings upgrade"
    );
    let mut info = json!({"network":network, "version":version,"compiler":input.compiler,
        "contracts":input.pairs.len(),"inputs":input.selection.calls.len(),
        "excludedNonExports":input.selection.excluded,"client":"stellar-colibri 1.0.0",
        "memoryLimitBytes":settings.limits.memory_bytes});
    let extra = if let Some(other) = extra_port {
        ensure!(
            port != other,
            "control and comparison endpoints must differ"
        );
        let extra = setup::loopback(other, true)?;
        let (_, measured_version) = identify(&extra).await?;
        ensure!(
            version["version"] == "30.0.1"
                && version["commitHash"] == REVISION
                && measured_version["version"] == "30.0.1-rattle-metrics"
                && measured_version["commitHash"] == REVISION
                && measured_version["captiveCoreVersion"] == version["captiveCoreVersion"],
            "unexpected RPC builds"
        );
        let other_settings = get_network_resource_settings(&extra).await?;
        ensure!(
            settings.limits == other_settings.limits && settings.fees == other_settings.fees,
            "resource settings differ"
        );
        info["stockVersion"] = version;
        info["version"] = measured_version;
        info["meterSource"] = json!("stellar-rpc-preflight-v1");
        Some(extra)
    } else {
        None
    };
    fs::create_dir(dir).context("need a fresh capture directory under an existing parent")?;
    save(dir, "network.json", &info)?;
    for (name, content) in &input.files {
        fs::write(dir.join(name), content)?;
    }
    fs::write(dir.join("rpc-inputs.tsv"), &input.selection.selected)?;
    Ok(Servers {
        stock,
        extra,
        memory_limit: settings.limits.memory_bytes,
    })
}

fn applied(item: &Value, key: &str) -> Result<Value> {
    let events = item[key]
        .as_array()
        .context("missing setup events")?
        .iter()
        .map(|v| {
            Ok(wire::from_base64::<DiagnosticEvent>(
                v.as_str().context("invalid event")?,
            )?)
        })
        .collect::<Result<Vec<_>>>()?;
    let counts = metrics::counters(&events).map_err(anyhow::Error::msg)?;
    Ok(serde_json::to_value(counts)?)
}

async fn install(s: &setup::Setup, lane: usize, guest: &str, program: Program) -> Result<Value> {
    let mut row = s
        .deploy(lane, guest, &program.file, program.wasm)
        .await
        .with_context(|| format!("installing {}", program.file))?;
    // These are controls from applied setup transactions only. No applied
    // measurement can enter the invocation comparison in responses.jsonl.
    row["uploadCore"] = applied(&row, "uploadDiagnosticsXdr")?;
    row["creationCore"] = applied(&row, "diagnosticsXdr")?;
    Ok(row)
}

async fn deploy(setup: &setup::Setup, index: usize, pair: Pair) -> Result<Value> {
    let Pair { name, rust, rattle } = pair;
    let lane = index % 4;
    let a = install(setup, lane, &name, rust);
    let b = install(setup, lane, &name, rattle);
    let (rust, rattle) = if index.is_multiple_of(2) {
        (a.await?, b.await?)
    } else {
        let rattle = b.await?;
        (a.await?, rattle)
    };
    ensure!(rust["id"] != rattle["id"], "contract ID collision");
    Ok(json!({"guest":name, "rust":rust, "rattle":rattle}))
}

async fn provision(
    port: u16,
    dir: &Path,
    pairs: Vec<Pair>,
) -> Result<(Source, BTreeMap<String, Value>)> {
    let setup = setup::Setup::new(port).await?;
    save(dir, "asset.json", &setup.asset)?;
    let mut rows = fs::File::create_new(dir.join("installed.jsonl"))?;
    let mut archive = fs::File::create_new(dir.join("deployments.jsonl"))?;
    let mut deployed = BTreeMap::new();
    let mut installs = stream::iter(pairs.into_iter().enumerate())
        .map(|(index, pair)| deploy(&setup, index, pair))
        .buffer_unordered(4);
    while let Some(row) = installs.next().await {
        let row = row?;
        let guest = row["guest"].as_str().context("missing guest")?.to_owned();
        append(&mut rows, &row)?;
        for side in ["rust", "rattle"] {
            let mut item = row[side].clone();
            item["guest"] = json!(guest);
            append(&mut archive, &item)?;
        }
        deployed.insert(guest, row);
        if deployed.len().is_multiple_of(10) {
            eprintln!("Deployed {} pairs", deployed.len());
        }
    }
    let (account, sequence) = setup.source().await?;
    save(
        dir,
        "simulator.json",
        &json!({"account":account.to_string(),"sequence":sequence.to_string()}),
    )?;
    Ok((Source { account, sequence }, deployed))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "funds accounts and deploys to a disposable loopback Quickstart ledger"]
async fn quickstart() -> Result<()> {
    let port = env::var("QUICKSTART_PORT")?.parse()?;
    let extra = env::var_os("PREFLIGHT_PORT")
        .map(|s| s.to_string_lossy().parse::<u16>())
        .transpose()?;
    let dir = PathBuf::from(env::var("CAPTURE")?);
    let input = inputs::read(Path::new(&env::var("PARITY")?))?;
    let servers = open(port, extra, &input, &dir).await?;
    let (source, deployed) = provision(port, &dir, input.pairs).await?;
    let mut file = fs::File::create_new(dir.join("responses.jsonl"))?;
    let mut groups = stream::iter(&input.selection.calls)
        .map(|call| servers.capture(&source, &deployed[&call.guest], call))
        .buffered(2);
    let mut total: usize = 0;
    while let Some(row) = groups.next().await {
        append(&mut file, &row?)?;
        total += 1;
        if total.is_multiple_of(100) {
            eprintln!("Simulated {total} pairs");
        }
    }
    ensure!(total == input.selection.calls.len(), "incomplete capture");
    if let Some(extra) = &servers.extra {
        ledgers::confirm(&dir, &servers.stock, extra).await?;
    }
    save(
        &dir,
        "finished.json",
        &json!({"pairs":deployed.len(),"methods":total,"submittedInvocations":0}),
    )?;
    eprintln!("Captured {total} pairs on {} contracts", deployed.len());
    Ok(())
}
