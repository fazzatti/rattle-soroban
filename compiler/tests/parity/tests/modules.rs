use crate::Pair;
use soroban_sdk::{map, symbol_short, vec};

#[test]
fn module_paths_aliases_and_distinct_helpers_produce_the_same_prices() {
    let p = Pair::new("modules");
    let e = p.env();
    for n in [0u32, 1, 2, 3, 100, u32::MAX - 5, u32::MAX - 1, u32::MAX] {
        let local = n.max(2);
        let remote = local.saturating_add(5);
        p.returns(
            "quote",
            (n,),
            map![
                e,
                (symbol_short!("local"), local),
                (symbol_short!("remote"), remote)
            ],
        );
        p.returns("row", (n,), vec![e, local, remote]);
        p.returns("cap", (n,), remote);
    }
}
