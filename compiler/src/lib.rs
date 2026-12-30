//! Compiler front end and native verification for the supported Rattle dialect.
// Source checking stops before code generation, so the editor never
// consumes some fields of the type-checked intermediate representation.
#[cfg_attr(not(feature = "compiler"), allow(dead_code))]
mod compiler;
mod manifest;
mod rust_lints;
#[cfg_attr(not(feature = "compiler"), allow(dead_code))]
mod soroban;
mod spec;

/// Rattle compiler package version written to direct protocol-30 contracts.
pub const COMPILER_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Rust SDK release targeted by the direct backend, independent of the
/// host protocol and of any SDK used by an external Cargo build.
pub const SDK_COMPATIBILITY_VERSION: &str = "30.1.0";

/// Check a single in-memory contract. This neither emits Wasm nor runs proofs.
/// A false postcondition can still be syntactically and semantically well typed.
pub fn check_source(source: &str) -> Result<(), String> {
    analyze_source(source).map(drop)
}

pub use soroban::{host_functions, HostFunction, SourceAnalysis, StorageInfo};
/// Normalize Rattle comparison glyphs outside comments and literals, as in the parser.
pub use spec::normalize as normalize_comparisons;

/// Run the same front end as check_source and retain the facts needed to
/// resolve symbolic storage keys and call responses in this source buffer.
pub fn analyze_source(source: &str) -> Result<SourceAnalysis, String> {
    match compiler::parse(source) {
        Ok(program) => {
            let mut info = SourceAnalysis::default();
            info.exports.extend(
                program
                    .0
                    .iter()
                    .filter(|f| matches!(f.output, compiler::Output::U32))
                    .map(|f| f.name.clone()),
            );
            if program.annotated() {
                for method in program.manifest(None)? {
                    for key in method.keys {
                        info.storage.insert(
                            key,
                            StorageInfo {
                                domain: "instance",
                                keys: vec![],
                                value: "u32".into(),
                            },
                        );
                    }
                    if let Some(auth) = method.effects.requires_auth {
                        info.storage.insert(
                            auth.value,
                            StorageInfo {
                                domain: "instance",
                                keys: vec![],
                                value: "Address".into(),
                            },
                        );
                    }
                    if let Some(event) = method.effects.emits {
                        info.numeric_events.insert(event.value.topic);
                    }
                }
            }
            Ok(info)
        }
        Err(legacy) => typed_result(source, legacy, soroban::analyze(source)),
    }
}

fn typed_result<T>(
    source: &str,
    legacy: syn::Error,
    result: Result<T, String>,
) -> Result<T, String> {
    match result {
        Err(_) if !soroban::explicit(source) => Err(compiler::parse_error(source, legacy)),
        result => result,
    }
}

#[cfg(feature = "compiler")]
mod imports;
#[cfg(feature = "compiler")]
pub use imports::embed_contract_files;
#[cfg(feature = "compiler")]
pub mod prover;
#[cfg(feature = "compiler")]
mod rattle;
#[cfg(feature = "compiler")]
pub mod report;
#[cfg(feature = "compiler")]
pub mod verifier;
#[cfg(feature = "compiler")]
mod wasm;
#[cfg(feature = "compiler")]
pub use manifest::OptimizationGoal;
#[cfg(feature = "compiler")]
pub use soroban::{client, inspect_sdk_wasm, interface, review, Interface, SdkArtifact};

/// Compilation prepares both proof inputs. Projecting a supported loop
/// summary requires local induction checks. Verifying the complete contract
/// still requires the source prover and independent Wasm replay.
#[cfg(feature = "compiler")]
pub struct Compilation {
    pub wasm: Vec<u8>,
    pub checks: Option<Checks>,
    /// Typed modules are already in the canonical form checked by replay.
    pub canonical: bool,
}

/// Direct dependencies of a method in a focused proof. A repeated call is
/// listed once here. Its exact count and order are still checked in the proof.
#[cfg(feature = "compiler")]
#[derive(Debug, Default, serde::Serialize)]
pub struct Callees {
    pub caller: String,
    pub entries: Vec<String>,
    pub helpers: Vec<String>,
    pub external: Vec<String>,
}

#[cfg(feature = "compiler")]
pub struct Checks {
    pub rattle_source: String,
    pub contracts: Vec<verifier::Contract>,
    /// Local dependencies and external boundaries of a focused source proof.
    pub calls: Vec<Callees>,
    target: Option<String>,
}

#[cfg(feature = "compiler")]
impl Checks {
    /// Apply exactly the same entry selection as the source projection. A
    /// focused check can never publish a replayable, whole-contract manifest.
    pub fn verify_wasm(
        &self,
        wasm: &[u8],
        output: Option<&std::path::Path>,
        report: Option<report::Report>,
    ) -> verifier::Result<()> {
        verifier::verify_all(wasm, &self.contracts, self.scope(output)?, report)
    }

    fn scope<'a>(
        &'a self,
        output: Option<&'a std::path::Path>,
    ) -> verifier::Result<verifier::Scope<'a>> {
        Ok(match self.target.as_deref() {
            Some(_) if output.is_some() => {
                return Err("Saved proof files require whole-contract verification.".into())
            }
            Some(name) => verifier::Scope::Function(name),
            None => verifier::Scope::Contract(output),
        })
    }
}

#[cfg(feature = "compiler")]
fn unknown_entry(name: &str) -> String {
    format!("No public entry point named '{name}'. Select a public function. Private helpers are checked through their callers.")
}

/// Prepare both proof inputs for one public root and reachable entries.
/// The emitted module always retains the complete original interface.
#[cfg(feature = "compiler")]
pub fn compile_function(source: &str, name: &str) -> Result<Compilation, String> {
    prepare(source, true, Some(name))
}

/// Select one typed Soroban entry while preserving the optimization
/// goal (and the full exported Wasm) of its corresponding whole build.
#[cfg(feature = "compiler")]
pub fn compile_function_for(
    source: &str,
    name: &str,
    goal: OptimizationGoal,
) -> Result<Compilation, String> {
    soroban::compile(source, true, false, Some(name), goal)
}

/// Collect checks for annotated contracts, or require them for every export.
/// The build CLI passes true unless the caller explicitly opts out.
#[cfg(feature = "compiler")]
pub fn compile(source: &str, require_proof: bool) -> Result<Compilation, String> {
    prepare(source, require_proof, None)
}

#[cfg(feature = "compiler")]
fn prepare(source: &str, require_proof: bool, target: Option<&str>) -> Result<Compilation, String> {
    let program = match compiler::parse(source) {
        Ok(program) => program,
        Err(err) => {
            return typed_result(
                source,
                err,
                soroban::compile(source, require_proof, false, target, OptimizationGoal::Cpu),
            )
        }
    };
    let checks = if require_proof || program.annotated() {
        if target == Some("__constructor") && program.0.iter().any(|f| f.name == "__constructor") {
            return Err(
                "Verify the whole contract to check its legacy address constructor.".into(),
            );
        }
        let contracts = program.manifest(target)?;
        Some(Checks {
            rattle_source: rattle::source(&program, &contracts, source, target)?,
            target: target.map(str::to_owned),
            calls: vec![],
            contracts,
        })
    } else {
        None
    };
    Ok(Compilation {
        wasm: wasm::emit(&program),
        checks,
        canonical: false,
    })
}

/// Parse the same language and emit the same instructions, skipping proof
/// obligations. Executable authorization and event calls stay in the Wasm.
#[cfg(feature = "compiler")]
pub fn compile_unverified(source: &str) -> Result<Compilation, String> {
    let program = match compiler::parse(source) {
        Ok(program) => program,
        Err(err) => {
            return typed_result(
                source,
                err,
                soroban::compile(source, false, true, None, OptimizationGoal::Cpu),
            )
        }
    };
    Ok(Compilation {
        wasm: wasm::emit(&program),
        checks: None,
        canonical: false,
    })
}

/// Build a typed Soroban module for a selected resource objective.
/// With verification enabled, prepare the same whole-contract obligations
/// as a normal verified build. Passing false explicitly skips those checks.
#[cfg(feature = "compiler")]
pub fn compile_for(
    source: &str,
    verify: bool,
    goal: OptimizationGoal,
) -> Result<Compilation, String> {
    soroban::compile(source, verify, !verify, None, goal)
}
