// Asset-like SDK uses select the shared XDR codec through normal lowering.
// No internal flag forces the optimization for this test.
pub(super) const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, Address, Env, MuxedAddress, String};
#[contract]
pub struct Units;
#[contractimpl]
impl Units {
    pub fn add(x:i128, y:i128) -> i128 reads {} { x + y }
    pub fn subtract(x:i128, y:i128) -> i128 reads {} { x - y }
    pub fn less(x:i128, y:i128) -> bool reads {} { x < y }
    pub fn at_most(x:i128, y:i128) -> bool reads {} { x <= y }
    pub fn greater(x:i128, y:i128) -> bool reads {} { x > y }
    pub fn at_least(x:i128, y:i128) -> bool reads {} { x >= y }
    pub fn equal(x:i128, y:i128) -> bool reads {} { x == y }
    pub fn different(x:i128, y:i128) -> bool reads {} { x != y }
    pub fn capacity(x:i128, y:i128) -> bool reads {} { x <= i128::MAX - y }
    pub fn destination(to:MuxedAddress) -> Address reads {} { to.address() }
    pub fn identifier(to:MuxedAddress) -> Option<u64> reads {} { to.id() }
    pub fn name(e:Env) -> String reads {} { String::from_str(&e, "Units") }
}"#;
