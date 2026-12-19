//! Compiler front end and native verification for the supported Rattle dialect.
mod compiler;
mod object;
mod spec;
pub mod verifier;

/// A relocatable object and optional obligations for the final linked module.
/// Only the optimized Wasm can discharge these obligations.
pub struct Compilation {
    pub object: Vec<u8>,
    pub checks: Option<Vec<verifier::Contract>>,
}

pub fn compile(source: &str, require_proof: bool) -> Result<Compilation, String> {
    let program = compiler::parse(source).map_err(|err| {
        let pos = err.span().start();
        format!("{}:{}: {err}", pos.line, pos.column + 1)
    })?;
    let annotated = program.0.iter().any(|f| !f.clauses.is_empty());
    let checks = (require_proof || annotated)
        .then(|| program.manifest())
        .transpose()?;
    Ok(Compilation {
        object: object::emit(&program),
        checks,
    })
}
