#![no_std]
use soroban_sdk::{contract, contractimpl, contracttype};

#[contracttype]
#[derive(Clone)]
pub struct Quote {
    pub r#type: u32,
    pub size: u32,
}

#[contract]
pub struct Keywords;

#[contractimpl]
impl Keywords {
    pub fn r#match(r#type: u32, size: u32) -> Quote {
        Quote { r#type, size }
    }

    pub fn r#move(quote: Quote) -> u32 {
        quote.r#type
    }
}
