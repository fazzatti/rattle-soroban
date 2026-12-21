//! Real protocol host, real compiled guest modules and a built-in asset.
//! Auth recording is used for successes. Negative tests explicitly configure
//! missing or wrong authorization and check rollback.
pub mod basics;
pub mod collectible;
pub mod delegation;
mod entrypoints;
pub mod lifecycle;
pub mod native;
#[cfg(feature = "openzeppelin")]
pub mod openzeppelin;
pub mod operations;
pub mod payments;
pub mod releases;
pub mod rwa;
pub mod sdk;
pub mod services;
pub mod settlement;
mod support;
#[cfg(feature = "upgrades")]
mod upgrades;
pub mod vault;
pub mod wallet;
