#![no_std]

use soroban_sdk::{contract, contracterror, contractimpl, Address, Env, Vec};

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum QuoteError {
    BatchSize = 1,
    ZeroWeight = 2,
    ZeroRate = 3,
    OverBudget = 4,
}

#[contract]
pub struct Shipping;

#[contractimpl]
impl Shipping {
    /// Charge each started kilogram, including a partial final kilogram.
    pub fn units(grams: u32) -> u32 {
        grams / 1000 + u32::from(!grams.is_multiple_of(1000))
    }

    /// Price one to four parcels. The caller supplies a rate in cents per unit.
    pub fn quote(weights: Vec<u32>, rate: u32, budget: Option<u64>) -> Result<u64, QuoteError> {
        if weights.is_empty() || weights.len() > 4 {
            return Err(QuoteError::BatchSize);
        }
        if rate == 0 {
            return Err(QuoteError::ZeroRate);
        }
        let mut cents = 0u64;
        for weight in weights {
            if weight == 0 {
                return Err(QuoteError::ZeroWeight);
            }
            cents += u64::from(Self::units(weight)) * u64::from(rate);
        }
        if budget.is_some_and(|cap| cents > cap) {
            return Err(QuoteError::OverBudget);
        }
        Ok(cents)
    }

    /// Record a personal estimate. A failed quote leaves the old value intact.
    pub fn save(
        e: Env,
        owner: Address,
        weights: Vec<u32>,
        rate: u32,
        budget: Option<u64>,
    ) -> Result<u64, QuoteError> {
        owner.require_auth();
        let cents = Self::quote(weights, rate, budget)?;
        e.storage().persistent().set(&owner, &cents);
        Ok(cents)
    }

    /// Anyone can read the most recent successful estimate.
    pub fn latest(e: Env, owner: Address) -> Option<u64> {
        e.storage().persistent().get(&owner)
    }
}
