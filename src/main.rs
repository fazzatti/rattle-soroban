mod compiler;
mod object;
mod spec;

use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

type BuildResult<T> = Result<T, Box<dyn std::error::Error>>;
const USAGE: &str =
    "usage: rattle-soroban build <file.rt> [--verify] [--smt-dir <dir>] [-o <file.wasm>]";
const PASS: &str = "PASS: all exported functions verified";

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
    let source = PathBuf::from(args.next().ok_or(USAGE)?);
    if cmd != "build" || source.extension().is_none_or(|ext| ext != "rt") {
        return Err(USAGE.into());
    }
    let mut verify = false;
    let mut output = None;
    let mut smt = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--verify" if !verify => verify = true,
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
    let program = compiler::parse(&source_text).map_err(|err| {
        let pos = err.span().start();
        format!(
            "{}:{}:{}: {err}",
            source.display(),
            pos.line,
            pos.column + 1
        )
    })?;
    // Specifications are never erased by accidentally omitting a flag.
    let annotated = program.0.iter().any(|f| !f.clauses.is_empty());
    let manifest = (verify || annotated || smt.is_some())
        .then(|| program.manifest())
        .transpose()
        .map_err(|err| format!("{}: {err}", source.display()))?;
    let object = object::emit(&program);
    let temp = env::temp_dir().join(format!("rattle-soroban-{}", std::process::id()));
    fs::create_dir(&temp)?;
    let checked = link(&temp, &object).and_then(|wasm| {
        if let Some(spec) = manifest {
            check(&temp, &wasm, &spec, smt.as_deref())
                .map_err(|e| format!("{}: {e}\nNo Wasm written.", source.display()))?;
        }
        Ok(wasm)
    });
    fs::remove_dir_all(temp)?;
    let wasm = checked?;
    publish(&output, &wasm)?;
    println!("{} ({} bytes)", output.display(), wasm.len());
    Ok(())
}

/// Give the Stellar CLI an isolated Cargo link target. No generated Rust source,
/// stale contract artifact or shared target directory enters the build.
fn link(dir: &Path, object: &[u8]) -> BuildResult<Vec<u8>> {
    let dir = dir.canonicalize()?;
    fs::create_dir(dir.join("src"))?;
    fs::write(dir.join("Cargo.toml"), include_str!("../link/Cargo.toml"))?;
    fs::write(dir.join("Cargo.lock"), include_str!("../link/Cargo.lock"))?;
    fs::write(dir.join("build.rs"), include_str!("../link/build.rs"))?;
    fs::write(dir.join("src/lib.rs"), include_str!("../link/src/lib.rs"))?;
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

/// Send the exact buffer that will be published to an isolated Python process.
/// Package the checker with the binary so it also works outside this checkout.
fn check(dir: &Path, wasm: &[u8], spec: &[u8], smt: Option<&Path>) -> BuildResult<()> {
    for (name, contents) in [
        ("inline.py", include_str!("../proof/inline.py")),
        ("machine.py", include_str!("../proof/machine.py")),
        ("wasm.py", include_str!("../proof/wasm.py")),
    ] {
        fs::write(dir.join(name), contents)?;
    }
    let manifest = dir.join("spec.json");
    fs::write(&manifest, spec)?;
    let python = env::var_os("RATTLE_PYTHON")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let venv = Path::new(env!("CARGO_MANIFEST_DIR")).join(".venv/bin/python");
            if venv.is_file() {
                venv
            } else {
                PathBuf::from("python3")
            }
        });
    let mut cmd = Command::new(&python);
    cmd.args(["-I", "-B"])
        .arg(dir.join("inline.py"))
        .arg(manifest)
        .arg("-");
    if let Some(path) = smt {
        cmd.arg("--smt-dir").arg(path);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run {}: {e}", python.display()))?;
    let sent = child.stdin.take().unwrap().write_all(wasm);
    let result = child.wait_with_output()?;
    let stdout = String::from_utf8(result.stdout)?;
    if !result.status.success() || stdout.lines().last() != Some(PASS) {
        return Err(format!(
            "verification failed ({}):\n{}{}",
            result.status,
            stdout,
            String::from_utf8_lossy(&result.stderr).trim_end()
        )
        .into());
    }
    sent?;
    print!("{stdout}");
    Ok(())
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
