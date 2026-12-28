use crate::Pair;
use soroban_sdk::{map, symbol_short, vec, Bytes};

const GUEST: &[u8] = include_bytes!("../files/rates.wasm");

#[test]
fn bytes_and_arguments_match_the_pinned_sdk_import() {
    let p = Pair::new("files");
    p.returns("code", (), (Bytes::from_slice(p.env(), GUEST), true));
    for n in [0u32, 42, u32::MAX] {
        p.returns("args", (n,), vec![p.env(), n]);
    }
}

#[test]
fn call_the_pinned_module_through_both_generated_clients() {
    let p = Pair::new("files");
    let target = p.env().register(GUEST, ());
    assert_eq!(target, p.rattle.env.register(GUEST, ()));
    for n in [0u32, 1, 2, 8, u32::MAX] {
        let local = n.max(2);
        let remote = local.saturating_add(5);
        p.returns(
            "lookup",
            (&target, n),
            map![
                p.env(),
                (symbol_short!("local"), local),
                (symbol_short!("remote"), remote)
            ],
        );
    }
}
