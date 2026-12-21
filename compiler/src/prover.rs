//! Run the upstream library proof locally. No network, long-lived worker,
//! or native executable for the contract is needed.
use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const CORE: &str = "bazel-out/k8-fastbuild/bin/library/core/core";
const TACTIC: &str = "pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n";

pub enum Verdict {
    Proved,
    Unproved(String),
}

pub fn prove(source: &str, temp: &Path, verbose: bool) -> crate::BuildResult<Verdict> {
    // Stellar plugin installs and source checkouts may use a symlink.
    let exe = env::current_exe()?.canonicalize()?;
    let root = exe
        .parent()
        .and_then(Path::parent)
        .ok_or("Missing compiler resources")?
        .join("prover");
    let recipe = fs::read_to_string(root.join("theorem.args")).map_err(|_| {
        "  ✗ Verification resources missing. Use the complete compiler or run make compiler in the checkout."
    })?;
    let input = temp.join("model.rt");
    let tactic = temp.join("Lib.antt");
    let theorem = temp.join("contract.theorem");
    fs::write(&input, source)?;
    fs::write(&tactic, TACTIC)?;

    let rattle = root.join("rattle");
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    let mut cmd = {
        let mut runner = Command::new(root.join("elfuse"));
        runner.arg("--clear-env").arg(rattle);
        runner
    };
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    let mut cmd = Command::new(rattle);
    cmd.current_dir(&root)
        .env_clear()
        .env("HOME", temp)
        .env("PATH", "/usr/bin:/bin");
    // Reuse upstream's pinned logic arguments. The Soroban subset only
    // needs core. Each invocation writes a fresh theorem in a private folder.
    let mut previous = "";
    for arg in recipe.lines() {
        match (previous, arg) {
            ("--crate-name", _) => cmd.arg("contract"),
            ("--threads", _) => cmd.arg("1"),
            ("--output", _) => cmd.arg(&theorem),
            _ => cmd.arg(arg),
        };
        previous = arg;
    }
    // The guest can stall even on a small model. Limit the lifetime of
    // this process and never mistake a partial theorem for a proof.
    let timeout = match env::var_os("RATTLE_PROVER_TIMEOUT_SECONDS") {
        Some(s) => s
            .to_string_lossy()
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("RATTLE_PROVER_TIMEOUT_SECONDS must be a positive integer")?,
        None => 180,
    };
    let log = temp.join("verifier.log");
    let mut child = cmd
        .arg("--interface")
        .arg(format!("{CORE}.rti"))
        .arg("--contracts")
        .arg(format!("{CORE}.contracts"))
        .arg("--antt")
        .arg(format!("Lib.antt={}", tactic.display()))
        .arg(input)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&log)?)
        .spawn()
        .map_err(|e| format!("  ✗ Cannot start the bundled verifier. {e}"))?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= Duration::from_secs(timeout.into()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("  ? Verification timed out after {timeout} seconds. Increase RATTLE_PROVER_TIMEOUT_SECONDS to retry.").into());
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    if status.success() && fs::metadata(theorem).is_ok_and(|m| m.len() > 0) {
        return Ok(Verdict::Proved);
    }
    let bytes = fs::read(&log)?;
    let error = String::from_utf8_lossy(&bytes);
    if status.code() == Some(127) {
        return Err(format!(
            "  ✗ Cannot start the bundled verifier. Check the prover installation and its runtime dependencies.\n{error}"
        ).into());
    }
    if !error.contains("has goals") {
        if !verbose {
            return Err("  ✗ Verification stopped\n\n    The verifier could not check this contract. Run with --verbose for details.".into());
        }
        return Err(format!("  ✗ Rattle did not produce a theorem ({status})\n\n{error}").into());
    }
    Ok(Verdict::Unproved(if verbose {
        format!("  ✗ Rattle / AnTT could not prove the source model\n{error}\nRattle proof input\n\n{source}")
    } else {
        "  ? Verification inconclusive\n\n    Could not prove all numeric properties. Run with --verbose for details.".into()
    }))
}
