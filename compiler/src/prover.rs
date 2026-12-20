//! Run the upstream library proof locally. No network, long-lived worker,
//! or native executable for the contract is needed.
use std::{env, fs, path::Path, process::Command};

const CORE: &str = "bazel-out/k8-fastbuild/bin/library/core/core";
const TACTIC: &str = "pub from Rattle.core.specs.Lemmas.Auto use auto as default_tactic\n";

pub enum Verdict {
    Proved,
    Unproved(String),
}

pub fn prove(source: &str, temp: &Path, verbose: bool) -> Result<Verdict, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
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
    fs::write(&input, source)
        .and_then(|_| fs::write(&tactic, TACTIC))
        .map_err(|e| e.to_string())?;

    let rattle = root.join("rattle");
    let mut cmd = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        let mut runner = Command::new(root.join("elfuse"));
        runner.arg("--clear-env").arg(rattle);
        runner
    } else {
        Command::new(rattle)
    };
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
    let result = cmd
        .arg("--interface")
        .arg(format!("{CORE}.rti"))
        .arg("--contracts")
        .arg(format!("{CORE}.contracts"))
        .arg("--antt")
        .arg(format!("Lib.antt={}", tactic.display()))
        .arg(input)
        .output()
        .map_err(|e| format!("  ✗ Cannot start the bundled verifier. {e}"))?;
    if result.status.success() && fs::metadata(theorem).is_ok_and(|m| m.len() > 0) {
        return Ok(Verdict::Proved);
    }
    let error = String::from_utf8_lossy(&result.stderr);
    if !error.contains("has goals") {
        if !verbose {
            return Err("  ✗ Verification stopped\n\n    The verifier could not check this contract. Run with --verbose for details.".into());
        }
        return Err(format!(
            "  ✗ Rattle did not produce a theorem ({})\n\n{error}",
            result.status
        ));
    }
    Ok(Verdict::Unproved(if verbose {
        format!("  ✗ Rattle / AnTT could not prove the numeric model\n{error}\nRattle proof input\n\n{source}")
    } else {
        "  ? Verification inconclusive\n\n    Could not prove all numeric properties. Run with --verbose for details.".into()
    }))
}
