#![no_std]
use soroban_sdk as sdk;
use soroban_sdk::Vec as Rows;

mod pricing {
    pub mod local {
        const MIN: u32 = 2;
        pub fn units(n: u32) -> u32 {
            n.max(MIN)
        }
    }
    pub mod remote {
        use super::local::units as base;
        const MIN: u32 = 5;
        pub fn units(n: u32) -> u32 {
            base(n).saturating_add(MIN)
        }
    }
    pub use remote::units as abroad;
}
mod views {
    use super::pricing::{self as price, local::units};
    use soroban_sdk::{contracttype as record, vec as list, Env as Host};

    #[record]
    pub struct Quote {
        pub local: u32,
        pub remote: u32,
    }
    pub fn pair(n: u32) -> Quote {
        Quote {
            local: units(n),
            remote: price::abroad(n),
        }
    }
    pub fn row(e: &Host, n: u32) -> soroban_sdk::Vec<u32> {
        list![e, units(n), crate::pricing::remote::units(n)]
    }
}
pub use views::Quote;

#[sdk::contract]
pub struct Rates;

#[sdk::contractimpl]
impl Rates {
    pub fn quote(n: u32) -> Quote {
        views::pair(n)
    }

    pub fn row(e: sdk::Env, n: u32) -> Rows<u32> {
        views::row(&e, n)
    }

    pub fn cap(n: u32) -> u32 {
        pricing::abroad(n)
    }
}
