use super::Pair;
use soroban_sdk::{map, Error, Symbol};

#[test]
fn a_published_event_and_snapshot_share_the_new_total() {
    let p = Pair::new("journal");
    let e = p.env();
    p.returns(
        "credit",
        (30u32,),
        map![
            e,
            (Symbol::new(e, "ledger"), 100u32),
            (Symbol::new(e, "total"), 30u32)
        ],
    );
    p.returns(
        "credit",
        (12u32,),
        map![
            e,
            (Symbol::new(e, "ledger"), 100u32),
            (Symbol::new(e, "total"), 42u32)
        ],
    );
    p.returns("read", (), 42u32);
}

#[test]
fn a_contract_error_called_error_keeps_its_wire_code_and_last_good_state() {
    let p = Pair::new("journal");
    p.returns("read", (), 0u32);
    p.compare("credit", (49u32,)).unwrap();
    assert_eq!(
        p.compare("credit", (51u32,)),
        Err(Error::from_contract_error(7))
    );
    p.returns("read", (), 49u32);
}
