use super::Pair;
use soroban_sdk::{symbol_short, Map};

#[test]
fn keyword_exports_use_the_unescaped_symbols_on_the_wire() {
    let p = Pair::new("keywords");
    for (kind, size) in [(0u32, u32::MAX), (8, 123), (u32::MAX, 0)] {
        // Build the map independently of the SDK's contracttype derive.
        let mut quote = Map::new(p.env());
        quote.set(symbol_short!("type"), kind);
        quote.set(symbol_short!("size"), size);
        p.returns("match", (kind, size), quote.clone());
        p.returns("move", (quote,), kind);
    }
}
