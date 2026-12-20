//! Compiler front end and native verification for the supported Rattle dialect.
mod compiler;
mod rattle;
pub mod report;
mod spec;
pub mod verifier;
mod wasm;

/// Compilation prepares the two proof inputs. It does not run either prover.
pub struct Compilation {
    pub wasm: Vec<u8>,
    pub checks: Option<Checks>,
}

pub struct Checks {
    pub rattle_source: String,
    pub contracts: Vec<verifier::Contract>,
}

/// Collect checks for annotated contracts, or require them for every export.
/// The build CLI passes true unless the caller explicitly opts out.
pub fn compile(source: &str, require_proof: bool) -> Result<Compilation, String> {
    let program = compiler::parse(source).map_err(|err| report::parse_error(source, err))?;
    let annotated = program.0.iter().any(|f| {
        !f.clauses.is_empty()
            || !f.effects.is_empty()
            || f.body.iter().any(|op| {
                matches!(
                    op,
                    compiler::Op::InitOwner(_)
                        | compiler::Op::RequireAuth(_)
                        | compiler::Op::Emit(_)
                )
            })
    });
    let checks = if require_proof || annotated {
        let contracts = program.manifest()?;
        Some(Checks {
            rattle_source: rattle::source(&program, &contracts, source)?,
            contracts,
        })
    } else {
        None
    };
    Ok(Compilation {
        wasm: wasm::emit(&program),
        checks,
    })
}

/// Parse the same language and emit the same instructions, skipping proof
/// obligations. Executable authorization and event calls stay in the Wasm.
pub fn compile_unverified(source: &str) -> Result<Compilation, String> {
    let program = compiler::parse(source).map_err(|err| report::parse_error(source, err))?;
    Ok(Compilation {
        wasm: wasm::emit(&program),
        checks: None,
    })
}
