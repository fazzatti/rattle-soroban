use rattle_soroban::{
    compile,
    verifier::{verify, Contract},
};

use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

type BuildResult<T> = Result<T, Box<dyn std::error::Error>>;
const USAGE: &str =
    "usage: rattle-soroban build <file.rt> [--verify] [--smt-dir <dir>] [-o <file.wasm>]
       rattle-soroban verify <spec.json> <file.wasm> [--smt-dir <dir>]";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rattle-soroban: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> BuildResult<()> {
    let mut args = env::args().skip(1);
    let Some(cmd) = args.next() else {
        return Err(USAGE.into());
    };
    if matches!(cmd.as_str(), "--help" | "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    if cmd == "verify" {
        let spec = args.next().ok_or(USAGE)?;
        let wasm = args.next().ok_or(USAGE)?;
        let output = match args.next().as_deref() {
            None => None,
            Some("--smt-dir") => Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            _ => return Err(USAGE.into()),
        };
        if args.next().is_some() {
            return Err(USAGE.into());
        }
        let declarations: Vec<Contract> = serde_json::from_slice(&fs::read(&spec)?)?;
        return verify(&fs::read(&wasm)?, &declarations, output.as_deref())
            .map_err(|err| format!("REJECT: {err}").into());
    }
    let source = PathBuf::from(args.next().ok_or(USAGE)?);
    if cmd != "build" || source.extension().is_none_or(|ext| ext != "rt") {
        return Err(USAGE.into());
    }
    let mut require_proof = false;
    let mut output = None;
    let mut smt = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--verify" if !require_proof => require_proof = true,
            "-o" if output.is_none() => output = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--smt-dir" if smt.is_none() => smt = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            _ => return Err(USAGE.into()),
        }
    }
    let output = output.unwrap_or_else(|| {
        Path::new("out")
            .join(source.file_name().unwrap())
            .with_extension("wasm")
    });
    if output.extension().is_none_or(|ext| ext != "wasm")
        || smt.as_ref().is_some_and(|path| path.starts_with(&output))
    {
        return Err(USAGE.into());
    }
    let source_text = fs::read_to_string(&source)?;
    let compilation = compile(&source_text, require_proof || smt.is_some())
        .map_err(|err| format!("{}:{err}", source.display()))?;
    let temp = env::temp_dir().join(format!("rattle-soroban-{}", std::process::id()));
    fs::create_dir(&temp)?;
    let linked = link(&temp, &compilation.object);
    fs::remove_dir_all(temp)?;
    let wasm = linked?;
    if let Some(checks) = compilation.checks {
        verify(&wasm, &checks, smt.as_deref())
            .map_err(|e| format!("{}: REJECT: {e}\nNo Wasm written.", source.display()))?;
    }
    publish(&output, &wasm)?;
    println!("{} ({} bytes)", output.display(), wasm.len());
    Ok(())
}

/// Give the Stellar CLI an isolated Cargo link target. No generated Rust source,
/// stale contract artifact or shared target directory enters the build.
fn link(dir: &Path, object: &[u8]) -> BuildResult<Vec<u8>> {
    let dir = dir.canonicalize()?;
    fs::create_dir(dir.join("src"))?;
    fs::write(dir.join("Cargo.toml"), include_str!("link/Cargo.toml.in"))?;
    fs::write(dir.join("Cargo.lock"), include_str!("link/Cargo.lock.in"))?;
    fs::write(dir.join("build.rs"), include_str!("link/build.rs"))?;
    fs::write(dir.join("src/lib.rs"), include_str!("link/lib.rs"))?;
    fs::write(dir.join("contract.o"), object)?;
    let build = Command::new("stellar")
        .args([
            "contract",
            "build",
            "--optimize",
            "--locked",
            "--out-dir",
            "dist",
        ])
        .env("RATTLE_OBJECT", dir.join("contract.o"))
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .current_dir(&dir)
        .output()?;
    if !build.status.success() {
        return Err(format!(
            "stellar contract build failed ({}):\n{}{}",
            build.status,
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        )
        .into());
    }
    Ok(fs::read(dir.join("dist/rattle_contract.wasm"))?)
}

/// Avoid replacing a previous successful build with a partial file.
fn publish(output: &Path, wasm: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    let staging = output.with_extension(format!("wasm.{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&staging)?;
    let result = file.write_all(wasm).and_then(|_| {
        drop(file);
        fs::rename(&staging, output)
    });
    if result.is_err() {
        let _ = fs::remove_file(staging);
    }
    result
}
