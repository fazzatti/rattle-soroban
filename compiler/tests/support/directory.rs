//! Integration tests also get the freshly built compiler.
#[path = "isolated.rs"]
mod isolated;
pub(crate) use isolated::Case;
pub(crate) const CLI: &str = env!("CARGO_BIN_EXE_rattle-soroban");
