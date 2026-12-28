//! The only signing path is setup on a disposable Quickstart ledger.
//! Measured calls receive a public account ID and sequence, never a signer.
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use stellar_colibri::{
    Assembly, Client, Contract, ContractSource, DeployOptions, LocalSigner, NetworkConfig,
    RpcClient, SendOptions, TransactionBuilder, TransactionFee,
    asset::create_stellar_asset_contract, calculate_contract_id, contract::upload_operation,
    error::codes::STX_005, hash, helpers::asset_contract_id, http::HttpClient, ledger::keys,
    processes::reconcile_transaction, rpc::HttpRpc, send_transaction, simulate_transaction, values,
    wire,
};
use stellar_xdr::{
    AccountId, Asset, ContractExecutable, ContractId, ContractIdPreimage, CreateContractArgs,
    CreateContractArgsV2, Hash, HostFunction, Operation, OperationBody, ScAddress, ScVal,
    SorobanCredentials, TransactionMeta,
};
use tokio::sync::Mutex;

const PASS: &str = "Standalone Network ; February 2017";

fn local_client(port: u16, direct: bool) -> Result<Client> {
    ensure!(port >= 1000, "expected a Quickstart port");
    let origin = format!("http://127.0.0.1:{port}");
    let mut network = NetworkConfig::custom(PASS);
    network.set_allow_http(true)?;
    let path = if direct { "/" } else { "/soroban/rpc" };
    network.set_rpc_url(format!("{origin}{path}"))?;
    network.set_friendbot_url(format!("{origin}/friendbot"))?;
    // Ignore proxy settings and the Friendbot URL advertised by the node.
    let http = HttpClient::with_transport(
        reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()?,
    );
    let rpc = RpcClient::with_transport(HttpRpc::new(network.require_rpc_url()?, http.clone()));
    Ok(Client::with_clients(network, rpc, http))
}

pub fn loopback(port: u16, direct: bool) -> Result<RpcClient> {
    Ok(local_client(port, direct)?.rpc().clone())
}

struct Receipt {
    hash: String,
    ledger: u32,
    diagnostics: Vec<String>,
    preflight: Option<Value>,
}

// Keep the custom RPC's decimal strings separate from applied Core events.
// Do not retain a raw simulation or submission response in the receipts.
fn preflight(v: &Value) -> Result<Option<Value>> {
    if v.is_null() {
        return Ok(None);
    }
    let mut metrics = json!({});
    for key in ["memoryBytes", "cpuInstructions"] {
        let s = v[key].as_str().context("missing preflight counter")?;
        s.parse::<u64>().context("invalid preflight counter")?;
        metrics[key] = json!(s);
    }
    Ok(Some(metrics))
}

async fn install(
    client: &Client,
    signer: &LocalSigner,
    op: Operation,
    expected: ScVal,
) -> Result<Receipt> {
    let OperationBody::InvokeHostFunction(call) = &op.body else {
        bail!("expected a setup operation")
    };
    ensure!(
        op.source_account.is_none()
            && call.auth.is_empty()
            && matches!(
                &call.host_function,
                HostFunction::UploadContractWasm(_)
                    | HostFunction::CreateContract(CreateContractArgs {
                        contract_id_preimage: ContractIdPreimage::Asset(Asset::Native),
                        executable: ContractExecutable::StellarAsset,
                    })
                    | HostFunction::CreateContractV2(CreateContractArgsV2 {
                        contract_id_preimage: ContractIdPreimage::Address(_),
                        executable: ContractExecutable::Wasm(_),
                        ..
                    })
            ),
        "refusing a non-setup operation"
    );
    let rpc = client.rpc();
    let draft = TransactionBuilder::new(signer.public_key())
        .fee(TransactionFee::Base(100))
        .timeout(120)
        .operation(op)
        .build_with(rpc)
        .await?;
    let preview = simulate_transaction(&draft, rpc).await?;
    ensure!(!preview.needs_restore(), "setup requires restoration");
    ensure!(
        preview.return_value() == Some(&expected),
        "unexpected setup simulation result"
    );
    ensure!(
        preview
            .auth()
            .iter()
            .all(|a| matches!(a.credentials, SorobanCredentials::SourceAccount)),
        "unexpected authorization during setup"
    );
    let preflight = preflight(&preview.raw["preflightMetrics"])?;
    let assembly = Assembly {
        resource_fee: Some(preview.min_resource_fee),
        data: Some(preview.transaction_data),
        ..Default::default()
    }
    .with_auth(preview.result.context("missing setup result")?.auth)?;
    let signed = signer.sign_envelope(&assembly.assemble(&draft)?, PASS)?;
    let options = SendOptions::default();
    // A duplicate acknowledgement only permits polling the original hash.
    let receipt = match send_transaction(&signed, rpc, PASS, options).await {
        Err(error) if error.is(STX_005) => reconcile_transaction(&signed, rpc, PASS, options).await,
        sent => sent,
    }
    .map_err(|error| anyhow!("local setup submission failed ({})", error.code))?;
    ensure!(
        receipt.response.envelope_xdr == signed && receipt.return_value == Some(expected),
        "applied setup transaction or result differs"
    );
    // Some RPC versions only include diagnostic events in the applied meta.
    let events = match &receipt.response.result_meta_xdr {
        TransactionMeta::V4(meta) if receipt.response.diagnostic_events.is_empty() => {
            meta.diagnostic_events.as_slice()
        }
        _ => receipt.response.diagnostic_events.as_slice(),
    };
    Ok(Receipt {
        hash: receipt.hash,
        ledger: receipt.ledger,
        diagnostics: events
            .iter()
            .map(wire::base64)
            .collect::<stellar_colibri::Result<_>>()?,
        preflight,
    })
}

pub struct Setup {
    client: Client,
    source: AccountId,
    manager: ScAddress,
    native: ContractId,
    lanes: [Mutex<LocalSigner>; 4],
    pub asset: Value,
}

impl Setup {
    pub async fn new(port: u16) -> Result<Self> {
        let client = local_client(port, false)?;
        let network = client.rpc().network().await?;
        ensure!(
            network.passphrase == PASS && network.protocol_version == 30,
            "requires the standalone protocol-30 ledger"
        );
        let bot = client.friendbot()?;
        let accounts: [_; 5] =
            std::array::from_fn(|_| LocalSigner::generate_random().hide_secret());
        for signer in &accounts {
            bot.fund(&signer.public_key()).await?;
        }
        let [owner, a, b, c, d] = accounts;
        let native = asset_contract_id(PASS, &Asset::Native)?;
        let existing = client
            .ledger_entries()
            .get(keys::contract_instance(&native))
            .await?;
        let asset = if let Some(entry) = existing {
            ensure!(
                entry.instance()?.executable == ContractExecutable::StellarAsset,
                "unexpected executable at native asset ID"
            );
            json!({"contract": native.to_string(), "existing": true})
        } else {
            let receipt = install(
                &client,
                &owner,
                create_stellar_asset_contract(Asset::Native),
                ScVal::Address(ScAddress::Contract(native.clone())),
            )
            .await?;
            let mut item = json!({"contract":native.to_string(), "hash":receipt.hash,
                "ledger":receipt.ledger, "diagnosticsXdr":receipt.diagnostics});
            if let Some(m) = receipt.preflight {
                item["preflightMetrics"] = m;
            }
            item
        };
        Ok(Self {
            client,
            source: owner.public_key(),
            manager: a.address(),
            native,
            lanes: [a, b, c, d].map(Mutex::new),
            asset,
        })
    }

    pub async fn source(&self) -> Result<(AccountId, i64)> {
        let entry = self.client.ledger_entries().account(&self.source).await?;
        Ok((self.source.clone(), entry.seq_num.0))
    }

    fn constructor(&self, guest: &str) -> Result<Vec<ScVal>> {
        use values::string;
        let user = ScVal::Address(ScAddress::Account(self.source.clone()));
        let manager = ScVal::Address(self.manager.clone());
        let native = ScVal::Address(ScAddress::Contract(self.native.clone()));
        Ok(match guest {
            "counter" | "membership" => vec![user],
            "policy" => vec![user, manager],
            "invoice" => vec![user, native],
            "pickup" => vec![native],
            "credits" => vec![user, ScVal::from(100_000i128)],
            "collectible" => vec![
                string("https://example.org/")?,
                string("Collectible")?,
                string("COL")?,
                user,
            ],
            "vault" => vec![
                string("Local shares")?,
                string("SHR")?,
                native,
                ScVal::U32(2),
            ],
            "rwa" => vec![
                string("Local units")?,
                string("UNIT")?,
                user,
                manager.clone(),
                manager.clone(),
                manager,
            ],
            _ => vec![],
        })
    }

    pub async fn deploy(
        &self,
        lane: usize,
        guest: &str,
        file: &str,
        wasm: Vec<u8>,
    ) -> Result<Value> {
        // Hold the source across both sequence reads, even if the caller
        // schedules the same lane twice. Other lanes advance independently.
        let key = self
            .lanes
            .get(lane)
            .context("deployment lane must be 0..4")?
            .lock()
            .await;
        let digest = hash(&wasm);
        let code = hex::encode(digest);
        let salt = hash(format!("rattle-protocol-30:{guest}:{code}"));
        let id = calculate_contract_id(PASS, &key.address(), salt)?;
        let contract = Contract::new(self.client.clone(), ContractSource::WasmHash(Hash(digest)));
        let options = DeployOptions::default()
            .salt(salt)
            .raw_constructor(self.constructor(guest)?);
        let create = contract.deploy_operation(&key.public_key().into(), options)?;
        let upload = install(
            &self.client,
            &key,
            upload_operation(&wasm)?,
            values::bytes(digest)?,
        )
        .await?;
        let creation = install(
            &self.client,
            &key,
            create,
            ScVal::Address(ScAddress::Contract(id.clone())),
        )
        .await?;
        let mut item = json!({
            "id":id.to_string(), "code":code, "file":file,
            "upload":upload.hash, "uploadLedger":upload.ledger,
            "creation":creation.hash, "created":creation.ledger,
            "uploadDiagnosticsXdr":upload.diagnostics, "diagnosticsXdr":creation.diagnostics,
        });
        if let Some(m) = upload.preflight {
            item["uploadPreflightMetrics"] = m;
        }
        if let Some(m) = creation.preflight {
            item["preflightMetrics"] = m;
        }
        Ok(item)
    }
}
