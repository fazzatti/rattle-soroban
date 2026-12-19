//! Offline deployment comparison and optional read-only Testnet fetch.
mod properties;
#[cfg(test)]
mod tests;

use rattle_soroban::verifier::{digest, Result};
use std::{
    env, fs,
    path::Path,
    process::{Command, ExitCode},
};

const SAVED: &[u8] = include_bytes!("counter.wasm");
const RECEIPT: &str = include_str!("receipt.json");
const USAGE: &str = "usage: counter-replay <verified.wasm> [--live]";

fn fetch(id: &str) -> Result<Vec<u8>> {
    let dir = env::temp_dir().join(format!("counter-replay-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join("fetched.wasm");
    let fetched = (|| -> Result<_> {
        let status = Command::new("stellar")
            .args([
                "contract",
                "fetch",
                "--network",
                "testnet",
                "--no-cache",
                "--id",
                id,
                "--out-file",
            ])
            .arg(&path)
            .status()?;
        if !status.success() {
            return Err("Testnet fetch failed. Use 'make replay' for the saved deployment.".into());
        }
        Ok(fs::read(&path)?)
    })();
    fs::remove_dir_all(dir)?;
    fetched
}

fn compare(bytes: &[u8], live: bool) -> Result<()> {
    let receipt: serde_json::Value = serde_json::from_str(RECEIPT)?;
    if receipt["wasm_sha256"] != digest(SAVED) || receipt["bytes"] != SAVED.len() {
        return Err("saved module does not match the deployment receipt".into());
    }
    if bytes != SAVED {
        return Err(
            "build differs from the deployment. Check the compiler and Stellar CLI versions."
                .into(),
        );
    }
    println!("Verified build matches the saved deployment byte for byte.");
    if live {
        let id = receipt["contract"].as_str().ok_or("missing contract ID")?;
        if fetch(id)? != SAVED {
            return Err("Testnet module differs from the saved deployment".into());
        }
        println!("Fresh Testnet fetch matches the build.");
    }
    Ok(())
}

fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let path = args.next().ok_or(USAGE)?;
    let live = match args.next() {
        None => false,
        Some(flag) if flag == "--live" && args.next().is_none() => true,
        _ => return Err(USAGE.into()),
    };
    let wasm = fs::read(path)?;
    compare(&wasm, live)?;
    properties::prove(&wasm, Some(Path::new("out/deployment-proof")))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("counter-replay: {err}");
            ExitCode::FAILURE
        }
    }
}
