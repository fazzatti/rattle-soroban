//! Explicit opt-in to the real Rust SDK toolchain. Never used for .rt
//! compilation, verification, source analysis or migration. Cargo can run
//! build scripts and procedural macros from the chosen project.
use super::*;
use rattle_soroban::{inspect_sdk_wasm, SdkArtifact};

#[derive(Default)]
struct Options {
    source: Option<PathBuf>,
    output: Option<PathBuf>,
    expected: Option<PathBuf>,
    cargo: Vec<String>,
    verbose: bool,
    unverified: bool,
}

fn parse(mut args: impl Iterator<Item = String>, building: bool) -> BuildResult<Options> {
    let mut opts = Options::default();
    let mut flags = std::collections::BTreeSet::new();
    while let Some(arg) = args.next() {
        if arg.starts_with('-') && !flags.insert(arg.clone()) {
            return Err(format!("Duplicate SDK option {arg}.").into());
        }
        let mut value = || {
            args.next()
                .filter(|s| !s.is_empty() && !s.starts_with('-'))
                .ok_or_else(|| format!("Missing value after {arg}."))
        };
        match arg.as_str() {
            "--verbose" => opts.verbose = true,
            "--expect-spec" => opts.expected = Some(value()?.into()),
            "--unverified" if building => opts.unverified = true,
            "--manifest-path" if building && opts.source.is_none() => {
                opts.source = Some(value()?.into())
            }
            "-o" if building => {
                let path = PathBuf::from(value()?);
                if path.extension().is_none_or(|s| s != "wasm") {
                    return Err("Choose a .wasm output for the SDK build.".into());
                }
                opts.output = Some(path);
            }
            "--package" | "--features" | "--profile" if building => {
                let v = value()?;
                opts.cargo.extend([arg, v]);
            }
            "--all-features" | "--no-default-features" if building => opts.cargo.push(arg),
            _ if !arg.starts_with('-') && opts.source.is_none() => opts.source = Some(arg.into()),
            _ => return Err(format!("Unexpected SDK argument {arg}.\n{USAGE}").into()),
        }
    }
    if building && !opts.unverified {
        return Err("build-sdk requires --unverified. It runs Cargo on trusted Rust projects and cannot prove Rattle clauses.".into());
    }
    if flags.contains("--all-features")
        && (flags.contains("--features") || flags.contains("--no-default-features"))
    {
        return Err("Use --all-features alone or specify a feature selection.".into());
    }
    Ok(opts)
}

fn read(path: &Path) -> BuildResult<Vec<u8>> {
    if !path.is_file() {
        return Err(format!("Expected a Wasm file at {}.", path.display()).into());
    }
    Ok(fs::read(path)?)
}

fn examine(wasm: &[u8], reference: Option<&SdkArtifact>, verbose: bool) -> BuildResult<()> {
    let info = inspect_sdk_wasm(wasm)?;
    if let Some(expected) = reference {
        if info.specification != expected.specification {
            return Err("SDK specification differs from the expected contract, including types, events and documentation.".into());
        }
        println!("  Matching contractspecv0 entries.");
    }
    println!(
        "  Protocol 30 ABI, {} functions, {} production host imports",
        info.functions.len(),
        info.imports.len()
    );
    if verbose {
        for (name, n) in info.functions {
            println!("  Export   {name} ({n} arguments)");
        }
        for name in info.imports {
            println!("  Import   {name}");
        }
        println!("  SHA-256  {}", digest(wasm));
    }
    Ok(())
}

fn build(
    manifest: &Path,
    flags: &[String],
    stage: &Path,
    verbose: bool,
) -> BuildResult<(PathBuf, Vec<u8>)> {
    let mut cmd = stellar()?;
    let build = cmd
        .current_dir(manifest.parent().unwrap())
        .args([
            "contract",
            "build",
            "--optimize=true",
            "--locked",
            "--manifest-path",
        ])
        .arg(manifest)
        .args(flags)
        .arg("--out-dir")
        .arg(stage)
        .output()
        .map_err(|e| format!("Cannot run stellar contract build. {e}"))?;
    if verbose || !build.status.success() {
        eprint!(
            "{}{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
    }
    if !build.status.success() {
        return Err(format!("Stellar SDK build failed ({}).", build.status).into());
    }

    // Read exactly one fresh regular file. Never guess an artifact name
    // from a package name or fall back to a stale file in Cargo's cache.
    let mut outputs = vec![];
    for entry in fs::read_dir(stage)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|s| s == "wasm") && entry.file_type()?.is_file() {
            outputs.push(path);
        }
    }
    let [path] = outputs.as_slice() else {
        return Err(format!(
            "Expected one SDK Wasm, found {}. Select one cdylib with --package.",
            outputs.len()
        )
        .into());
    };
    let name = Path::new("out/unverified").join(path.file_name().unwrap());
    Ok((name, read(path)?))
}

pub(super) fn run(args: impl Iterator<Item = String>, building: bool) -> BuildResult<()> {
    let opts = parse(args, building)?;
    let source = opts.source.ok_or(USAGE)?;
    let expected = opts
        .expected
        .as_deref()
        .map(|path| -> BuildResult<_> { Ok(inspect_sdk_wasm(&read(path)?)?) })
        .transpose()?;
    if !building {
        println!("Inspecting {} (structural checks only)", source.display());
        return examine(&read(&source)?, expected.as_ref(), opts.verbose);
    }
    if source.file_name().is_none_or(|s| s != "Cargo.toml")
        || !source.is_file()
        || source.is_symlink()
    {
        return Err(
            "Pass the Cargo.toml of a trusted SDK project. Use build for .rt files.".into(),
        );
    }
    let manifest = source.canonicalize()?;
    let stage = env::temp_dir()
        .canonicalize()?
        .join(format!("rattle-sdk-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&stage)?;
    println!("Building {} with the Rust SDK", manifest.display());
    report::skipped();
    let result = build(&manifest, &opts.cargo, &stage, opts.verbose);
    fs::remove_dir_all(stage)?;
    let (default, bytes) = result?;
    examine(&bytes, expected.as_ref(), opts.verbose)?;
    let output = opts.output.unwrap_or(default);
    publish(&output, &bytes).map_err(|err| format!("Cannot write {}. {err}", output.display()))?;
    report::success(format_args!(
        "  ✓ Built {} ({} bytes)",
        output.display(),
        bytes.len()
    ));
    Ok(())
}
