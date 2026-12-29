mod migration;
mod rust_lints;
mod sdk;

use rattle_soroban::{
    compile, compile_for, compile_function, compile_function_for, compile_unverified, prover,
    report::{self, Report},
    verifier::{digest, verify_with_report, Contract},
    OptimizationGoal,
};

use std::{
    env, fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

type BuildResult<T> = Result<T, Box<dyn std::error::Error>>;
const USAGE: &str = "Rattle Soroban

  rattle-soroban migrate [file.rs | Cargo.toml | directory] [--out <dir>] [--dry-run]
    [--package <name>] [--features <list>] [--no-default-features | --all-features]
  rattle-soroban build <file.rt> [--optimize-for cpu|memory] [--unverified]
    [--smt-dir <dir>] [-o <file.wasm>] [--verbose]
  rattle-soroban build-sdk <Cargo.toml> --unverified [--package <name>] [--features <list>]
    [--no-default-features | --all-features] [--profile <name>] [--expect-spec <file.wasm>]
    [-o <file.wasm>] [--verbose]
  rattle-soroban inspect-sdk <file.wasm> [--expect-spec <file.wasm>] [--verbose]
  rattle-soroban verify <file.rt> [--function <name> | --smt-dir <dir>] [--verbose]
    [--optimize-for cpu|memory]
    [--expand] [--explain] [--compare <receipt.json>] [--profile sep41@0.5.2]
    [--counterexample <case.json>]
  rattle-soroban verify-linked <manifest.toml> [--smt-dir <new-dir>] [--verbose]
  rattle-soroban replay-case <file.rt> <case.json> [--optimize-for cpu|memory] [--host-test <new.rs>]
  rattle-soroban verify <spec.json> <file.wasm> [--smt-dir <dir>] [--verbose]
  rattle-soroban client <file.wasm> [--name Client]
  rattle-soroban interface <file.wasm> [--name Interface]

  Migrate copies supported Rust SDK source into a new rattle/ directory.
  Build-sdk runs Stellar CLI and Cargo on trusted projects with a locked dependency graph.
  Inspect-sdk checks protocol metadata, host imports and the published function table.
  --expect-spec     Require identical decoded SDK declarations in the reference Wasm
  Build checks the Rattle model and final Wasm by default.
  --optimize-for    Typed Soroban builds default to cpu. Memory can defer a 64 KiB page.
  Verify checks source and Wasm without writing the module.
  With a saved spec and Wasm, verify rechecks the Wasm only.
  --version         Show the compiler version
  Client generates declarations to call another contract.
  Interface generates the public declarations a new implementation must satisfy.
  --unverified      Skip verification and write to out/unverified/ by default
  --function <name> Verify one public entry and the local functions it calls
  --smt-dir <dir>   Save evidence in a new or empty directory after verification
  --expand          Show the rule definitions applied to each function
  --explain         Show proved obligations, scope and assumptions
  --compare         Require preservation of the previous guarantees
  --profile         Require a versioned interface and rule checklist
  --counterexample  Write one failing model to a new file for replay
  -o <file.wasm>    Choose where to write the compiled Wasm
  --verbose         Show Rattle / AnTT diagnostics, Wasm hash, Z3 version and proof details";

fn main() -> ExitCode {
    let mut args = env::args().skip(1).peekable();
    let command = args.next();
    let (result, failure) = match command.as_deref() {
        Some("--version" | "-V") => {
            println!("rattle-soroban {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("migrate") => (
            migration::run(args),
            "Migration stopped. Rust sources were left untouched.",
        ),
        Some("build-sdk") => (
            sdk::run(args, true),
            "SDK build stopped. No new output published.",
        ),
        Some("inspect-sdk") => (sdk::run(args, false), "SDK inspection failed."),
        Some("build") => (build(args, false), "Build failed. No new Wasm written."),
        Some("verify-linked") => (
            linked(args),
            "Linked verification stopped. No settlement proof produced.",
        ),
        Some("replay-case") => (replay(args), "No violation reproduced."),
        Some("verify")
            if args.peek().is_some_and(|p| {
                p.ends_with(".rt")
                    || matches!(
                        p.as_str(),
                        "--function"
                            | "--optimize-for"
                            | "--expand"
                            | "--explain"
                            | "--compare"
                            | "--profile"
                            | "--counterexample"
                    )
            }) =>
        {
            (
                build(args, true),
                "Verification stopped. No new Wasm written.",
            )
        }
        Some("verify") => (verify(args), "Verification stopped. No proof produced."),
        Some("client") => (declarations(args, false), "No client written."),
        Some("interface") => (declarations(args, true), "No interface written."),
        Some("--help" | "-h") => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report::failure(error, failure);
            ExitCode::FAILURE
        }
    }
}

fn declarations(mut args: impl Iterator<Item = String>, interface: bool) -> BuildResult<()> {
    let wasm = args.next().ok_or(USAGE)?;
    let rest = args.collect::<Vec<_>>();
    let name = match rest.as_slice() {
        [] if interface => "Interface",
        [] => "Client",
        [flag, id] if flag == "--name" => id,
        _ => return Err(USAGE.into()),
    };
    let bytes = fs::read(&wasm).map_err(|e| format!("Cannot read {wasm}. {e}"))?;
    let source = if interface {
        rattle_soroban::interface(&bytes, name)?.source
    } else {
        rattle_soroban::client(&bytes, name)?
    };
    print!("{source}");
    Ok(())
}

fn verify(mut args: impl Iterator<Item = String>) -> BuildResult<()> {
    let spec = args.next().ok_or(USAGE)?;
    let wasm = args.next().ok_or(USAGE)?;
    let mut output = None;
    let mut report = Report::default();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--smt-dir" if output.is_none() => {
                output = Some(PathBuf::from(args.next().ok_or(USAGE)?))
            }
            "--verbose" if !report.verbose => report.verbose = true,
            _ => return Err(USAGE.into()),
        }
    }
    println!("Verifying {wasm} against {spec} (Wasm only)\n");
    let manifest = fs::read(&spec).map_err(|e| format!("Cannot read {spec}. {e}"))?;
    let declarations: Vec<Contract> = serde_json::from_slice(&manifest)
        .map_err(|e| format!("Invalid specification in {spec}. {e}"))?;
    let bytes = fs::read(&wasm).map_err(|e| format!("Cannot read {wasm}. {e}"))?;
    verify_with_report(&bytes, &declarations, output.as_deref(), report)?;
    report::complete(output.as_deref());
    Ok(())
}

fn linked(mut args: impl Iterator<Item = String>) -> BuildResult<()> {
    let path = PathBuf::from(args.next().ok_or(USAGE)?);
    let (mut verbose, mut directory) = (false, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--verbose" if !verbose => verbose = true,
            "--smt-dir" if directory.is_none() => {
                directory = Some(PathBuf::from(args.next().ok_or(USAGE)?))
            }
            _ => return Err(USAGE.into()),
        }
    }
    let report = rattle_soroban::review::linked::verify(&path, verbose, directory.as_deref())?;
    report::success("Linked regulated-vault@1 scenario verified.");
    for row in report {
        println!("  {row}");
    }
    Ok(())
}

fn replay(mut args: impl Iterator<Item = String>) -> BuildResult<()> {
    let source = PathBuf::from(args.next().ok_or(USAGE)?).canonicalize()?;
    let case = PathBuf::from(args.next().ok_or(USAGE)?);
    let (mut goal, mut host) = (None, None);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--optimize-for" if goal.is_none() => {
                goal = Some(match args.next().as_deref() {
                    Some("memory") => OptimizationGoal::Memory,
                    Some("cpu") => OptimizationGoal::Cpu,
                    _ => return Err(USAGE.into()),
                })
            }
            "--host-test" if host.is_none() => {
                host = Some(PathBuf::from(args.next().ok_or(USAGE)?))
            }
            _ => return Err(USAGE.into()),
        }
    }
    let root = source.parent().ok_or(USAGE)?;
    let (text, _) = rattle_soroban::embed_contract_files(fs::read_to_string(&source)?, root, root)?;
    let module = compile_for(&text, true, goal.unwrap_or_default())?;
    let witness = module
        .checks
        .unwrap()
        .replay_case(&module.wasm, &case, host.as_deref())?;
    println!("Reproduced a failing model (symbolic, no ledger history).\n{witness}");
    Ok(())
}

fn build(mut args: impl Iterator<Item = String>, check_only: bool) -> BuildResult<()> {
    let mut source = None;
    let mut verification = None;
    let mut goal = None;
    let mut target = None;
    let mut output = None;
    let mut smt = None;
    let (mut expand, mut explain) = (false, false);
    let (mut baseline, mut profile, mut capture) = (None, None, None);
    let mut report = Report::default();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--expand" if !expand => expand = true,
            "--explain" if !explain => explain = true,
            "--compare" if baseline.is_none() => {
                baseline = Some(PathBuf::from(args.next().ok_or(USAGE)?))
            }
            "--counterexample" if capture.is_none() => {
                capture = Some(PathBuf::from(args.next().ok_or(USAGE)?))
            }
            "--profile" if profile.is_none() => profile = Some(args.next().ok_or(USAGE)?),
            "--optimize-for" if goal.is_none() => {
                goal = Some(match args.next().as_deref() {
                    Some("cpu") => OptimizationGoal::Cpu,
                    Some("memory") => OptimizationGoal::Memory,
                    _ => return Err("Choose cpu or memory after --optimize-for.".into()),
                });
            }
            "--function" if !check_only => {
                return Err(
                    "Use verify <file.rt> --function <name>. A build checks the whole contract."
                        .into(),
                )
            }
            "--function" if target.is_some() => {
                return Err("Select one function per verification.".into())
            }
            "--function" => {
                let name = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .ok_or("Provide a public function name after --function.")?;
                target = Some(name);
            }
            "--verify" | "--unverified" if verification.is_none() => {
                verification = Some(flag == "--verify")
            }
            "--verify" | "--unverified" => {
                return Err(
                    "Choose just one verification mode. Verification is on by default.".into(),
                )
            }
            "--verbose" if !report.verbose => report.verbose = true,
            "-o" if output.is_none() => output = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            "--smt-dir" if smt.is_none() => smt = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
            file if !file.starts_with('-') && file.ends_with(".rt") && source.is_none() => {
                source = Some(PathBuf::from(file));
            }
            _ => return Err(USAGE.into()),
        }
    }
    let source = source.ok_or(USAGE)?;
    if check_only && (verification == Some(false) || output.is_some()) {
        return Err("Source verification always checks both stages and writes no Wasm. Use build to produce a module.".into());
    }
    if target.is_some() && smt.is_some() {
        return Err(
            "Saved proof files require whole-contract verification. Omit --function or --smt-dir."
                .into(),
        );
    }
    let verify = verification.unwrap_or(true);
    if !verify && smt.is_some() {
        return Err(
            "Cannot use --smt-dir with --unverified. Proof files require verification.".into(),
        );
    }
    let review_requested =
        expand || explain || baseline.is_some() || profile.is_some() || capture.is_some();
    if review_requested && !verify {
        return Err("Proof review requires verification.".into());
    }
    if let (Some(file), Some(dir)) = (&baseline, &smt) {
        if dir.exists() && file.canonicalize()?.starts_with(dir.canonicalize()?) {
            return Err("Save new proofs in a different directory from the baseline.".into());
        }
    }
    let output = output.unwrap_or_else(|| {
        let dir = if verify { "out" } else { "out/unverified" };
        Path::new(dir)
            .join(source.file_name().unwrap())
            .with_extension("wasm")
    });
    if output.extension().is_none_or(|ext| ext != "wasm")
        || smt.as_ref().is_some_and(|path| path.starts_with(&output))
    {
        return Err(USAGE.into());
    }
    let source_text = fs::read_to_string(&source)
        .map_err(|err| format!("Cannot read {}. {err}", source.display()))?;
    let file = source.canonicalize()?;
    let root = file.parent().unwrap();
    let (source_text, dependencies) =
        rattle_soroban::embed_contract_files(source_text, root, root)?;
    if !check_only
        && output
            .canonicalize()
            .is_ok_and(|p| dependencies.contains(&p))
    {
        return Err("Choose an output other than an imported Wasm file.".into());
    }
    let compilation = if let Some(name) = &target {
        match goal {
            Some(mode) => compile_function_for(&source_text, name, mode),
            None => compile_function(&source_text, name),
        }
    } else if let Some(goal) = goal {
        compile_for(&source_text, verify, goal)
    } else if verify {
        compile(&source_text, true)
    } else {
        compile_unverified(&source_text)
    }
    .map_err(|err| format!("  ✗ Cannot compile {}\n\n    {err}", source.display()))?;
    if let Some(name) = &target {
        println!("Verifying {name} in {}\n", source.display());
        report::calls(&compilation.checks.as_ref().unwrap().calls);
    } else if verify {
        println!("Verifying {}\n", source.display());
    } else {
        println!("Building {}\n", source.display());
        report::skipped();
    }
    let review = if review_requested || (smt.is_some() && compilation.canonical) {
        let checks = compilation.checks.as_ref().unwrap();
        let review = checks.review(&compilation.wasm, baseline.as_deref(), profile.as_deref())?;
        if expand {
            review.expand();
        }
        Some(review)
    } else {
        None
    };
    let temp = env::temp_dir().join(format!("rattle-soroban-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&temp)?;
    let built = (|| -> BuildResult<_> {
        let temp = temp.canonicalize()?;
        let proof = compilation
            .checks
            .map(|checks| {
                prover::prove(&checks.rattle_source, report.verbose)
                    .map(|verdict| (checks, verdict))
            })
            .transpose()?;
        let wasm = if compilation.canonical {
            compilation.wasm
        } else {
            optimize(&temp, &compilation.wasm)?
        };
        Ok((wasm, proof))
    })();
    fs::remove_dir_all(temp)?;
    let (wasm, proof) = built?;
    if let Some((checks, verdict)) = proof {
        let module = if compilation.canonical {
            "Canonical Wasm"
        } else {
            "Optimized Wasm"
        };
        let check = |out, report, proved: Option<&prover::Theorem>| -> BuildResult<()> {
            let result = match (&review, proved) {
                (Some(plan), Some(theorem)) => plan.verify(theorem, &checks, &wasm, out, report),
                _ => checks.verify_wasm(&wasm, out, report),
            };
            if let Err(mut error) = result {
                if let (Some(path), Some(witness)) = (
                    &capture,
                    error.downcast_mut::<rattle_soroban::review::Violation>(),
                ) {
                    witness.save(&checks, path).map_err(|why| {
                        format!(
                            "{witness}\nCannot save a new counterexample in {}. {why}",
                            path.display()
                        )
                    })?;
                    println!("Symbolic counterexample written to {}", path.display());
                }
                return Err(error);
            }
            Ok(())
        };
        let theorem = match verdict {
            prover::Verdict::Proved(theorem) => theorem,
            prover::Verdict::Unproved(error) => {
                // A failed tactic need not mean the property is false. Try to
                // supply an independent Wasm counterexample, never publish files.
                if report.verbose {
                    println!("  {module}");
                    report.module(&digest(&wasm), wasm.len());
                    if let Err(witness) = check(None, None, None) {
                        return Err(format!("{witness}\n\n{error}").into());
                    }
                } else {
                    check(None, None, None)?;
                }
                return Err(error.into());
            }
        };
        if report.verbose {
            report::success("  ✓ Rattle / AnTT         Source model verified");
            println!("\n  {module}");
        }
        check(smt.as_deref(), Some(report), Some(&theorem))?;
        if let Some(dir) = &smt {
            if review.is_none() {
                fs::write(dir.join("model.rt"), checks.rattle_source)?;
            }
        }
        if let Some(review) = &review {
            if explain {
                review.explain();
            }
        }
        if let Some(name) = target {
            report::success(format_args!("\nVerification complete for {name}."));
        } else {
            report::complete(smt.as_deref());
        }
    } else if report.verbose {
        println!("  SHA-256  {}\n", digest(&wasm));
    }
    if check_only {
        return Ok(());
    }
    publish(&output, &wasm).map_err(|err| format!("Cannot write {}. {err}", output.display()))?;
    report::success(format_args!(
        "  ✓ Built {} ({} bytes)",
        output.display(),
        wasm.len()
    ));
    Ok(())
}

fn stellar() -> BuildResult<Command> {
    let bundled = env::current_exe()?
        .canonicalize()?
        .with_file_name("stellar");
    let optimizer = if bundled.is_file() {
        bundled
    } else {
        PathBuf::from("stellar")
    };
    Ok(Command::new(optimizer))
}

fn optimize(dir: &Path, wasm: &[u8]) -> BuildResult<Vec<u8>> {
    fs::write(dir.join("input.wasm"), wasm)?;
    let build = stellar()?
        .args([
            "contract",
            "optimize",
            "--wasm",
            "input.wasm",
            "--wasm-out",
            "output.wasm",
        ])
        .current_dir(dir)
        .output()
        .and_then(|output| {
            // Some launchers return status 127 for a missing executable
            // or runtime library, even when spawn itself succeeded.
            if output.status.code() == Some(127) {
                let detail = String::from_utf8_lossy(&output.stderr);
                return Err(std::io::Error::other(format!("Exit status 127. {detail}")));
            }
            Ok(output)
        })
        .map_err(|err| {
            format!(
                "Cannot run the Stellar CLI. Check PATH and the CLI's runtime dependencies.\n{err}"
            )
        })?;

    if !build.status.success() {
        return Err(format!(
            "  ✗ Stellar CLI could not optimize the contract ({}).\n\n{}{}",
            build.status,
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        )
        .into());
    }
    Ok(fs::read(dir.join("output.wasm"))?)
}

/// Avoid replacing a previous successful build with a partial file.
fn publish(output: &Path, wasm: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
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
