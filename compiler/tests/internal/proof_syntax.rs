//! Match the actual syntax before any optimization or capture rewriting.
use super::*;

#[test]
fn only_an_exact_two_principal_record_is_a_grant_key_view() {
    let pair = expr!(Pair {
        spender: y,
        owner: x
    });
    let sig = expr!(fn pair(x: Address, y: Address) -> Pair);
    assert_eq!(key_view(&sig, &pair).as_deref(), Some("pair"));
    for bad in [
        expr!(fn pair(&self, y: Address) -> Pair),
        expr!(fn pair((x, y): (Address,Address)) -> Pair),
        expr!(fn pair(x: Address) -> Pair),
    ] {
        assert_eq!(key_view(&bad, &pair), None);
    }
    assert_eq!(key_view(&sig, &expr!(Pair { owner: x, ..prior })), None);
    assert_eq!(
        key_view(
            &sig,
            &expr!(Pair {
                spender: x,
                owner: y
            })
        ),
        None
    );
}

#[test]
fn expanding_a_rule_keeps_quoted_contents_and_clarifies_paths() {
    let term: E = expr!(Policy::get(Limit[(a, b)], "x . y : z") == owner.id());
    assert_eq!(
        rules::generated(&term),
        r#"Policy::get(Limit[(a, b)], "x . y : z") == owner.id()"#
    );
}
