//! Compiler front end and native verification for the supported Rattle dialect.
mod compiler;
mod object;
pub mod report;
mod spec;
pub mod verifier;

/// A relocatable object and optional obligations for the final linked module.
/// Only the optimized Wasm can discharge these obligations.
pub struct Compilation {
    pub object: Vec<u8>,
    pub checks: Option<Vec<verifier::Contract>>,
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
    let checks = (require_proof || annotated)
        .then(|| program.manifest())
        .transpose()?;
    Ok(Compilation {
        object: object::emit(&program),
        checks,
    })
}

/// Parse the same language and emit the same instructions, skipping proof
/// obligations. Executable authorization and event calls stay in the Wasm.
pub fn compile_unverified(source: &str) -> Result<Compilation, String> {
    let program = compiler::parse(source).map_err(|err| report::parse_error(source, err))?;
    Ok(Compilation {
        object: object::emit(&program),
        checks: None,
    })
}
