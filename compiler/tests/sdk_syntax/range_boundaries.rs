//! Endpoint patterns and conditional SDK values at the wire boundary.
use crate::{error, model, rejected};

#[test]
fn ignored_payloads_still_test_the_variant_and_guard_precedence() {
    let source = r#"
        use core::ops::{Bound::Included, RangeBounds};
        use soroban_sdk::prng::{GenRange, Prng};
        struct Kind(u64);
        impl GenRange for Kind {
            type RangeBound = u64;
            fn gen_range(_p: &Prng, r: impl RangeBounds<u64>) -> Self {
                let lower = matches!(r.start_bound(), Included(_));
                Self(match r.end_bound() {
                    Included(_) => 1u64,
                    _ if lower => 2u64,
                    _ => 3u64,
                })
            }
        }
        #[contractimpl] impl Test {
            pub fn classify(e: Env, consume: bool) -> (u64, u64, u64)
                reads {}
                ensures { (consume && result.0 == 2) || (!consume && result.0 == 1) }
                ensures { result.1 == 2 && result.2 == 3 }
            {
                let p = e.prng();
                let mut one = 5u64..=5u64;
                if consume { let _ = one.next(); }
                let a = p.gen_range::<Kind>(one);
                let b = p.gen_range::<Kind>(4u64..);
                let c = p.gen_range::<Kind>(..4u64);
                (a.0, b.0, c.0)
            }
        }"#;
    model(source);
    let wrong = rejected(&source.replace("consume && result.0 == 2", "consume && result.0 == 1"));
    assert!(wrong.contains("ensures"), "{wrong}");

    // The discriminator is an implementation detail, never a u32 that
    // user code can pattern-match in place of the Bound variant.
    let bad = error(&source.replace("Included(_) => 1u64", "1u32 => 1u64"));
    assert!(bad.contains("match the GenRange bound"), "{bad}");
}

#[test]
fn containment_respects_an_exhausted_end_in_either_position() {
    // A saved inclusive range exposes an Excluded end after its last
    // iteration. Reusing that end as a lower bound reverses the operands
    // of the comparison, but must preserve the runtime inclusion bit.
    let source = r#"
        use core::ops::{Bound::Unbounded, RangeBounds};
        use soroban_sdk::prng::{GenRange, Prng};
        struct HasFive(bool);
        impl GenRange for HasFive {
            type RangeBound = u64;
            fn gen_range(_p: &Prng, r: impl RangeBounds<u64>) -> Self {
                Self(r.contains(&5u64))
            }
        }
        struct Neighbors(bool, bool);
        impl GenRange for Neighbors {
            type RangeBound = u64;
            fn gen_range(p: &Prng, r: impl RangeBounds<u64>) -> Self {
                let above = p.gen_range::<HasFive>((r.end_bound(), Unbounded));
                let below = p.gen_range::<HasFive>((Unbounded, r.end_bound()));
                Self(above.0, below.0)
            }
        }
        #[contractimpl] impl Test {
            pub fn probe(e: Env, consume: bool, edge: u64) -> (bool, bool)
                reads {}
                ensures { result.0 == (edge < 5 || (edge == 5 && !consume)) }
                ensures { result.1 == (edge > 5 || (edge == 5 && !consume)) }
            {
                let mut one = edge..=edge;
                if consume { let _ = one.next(); }
                let pair = e.prng().gen_range::<Neighbors>(one);
                (pair.0, pair.1)
            }
        }"#;
    model(source);
    for comparison in ["edge < 5", "edge > 5"] {
        let wrong = rejected(&source.replace(comparison, &format!("{comparison} || edge == 5")));
        assert!(wrong.contains("ensures"), "{comparison}: {wrong}");
    }
}

#[test]
fn ordinary_methods_named_like_range_accessors_keep_their_receiver() {
    let source = r#"
        struct RangeBounds(u32, u32);
        impl RangeBounds {
            fn start_bound(&self) -> u32 { self.0 }
            fn end_bound(&self) -> u32 { self.1 }
        }
        #[contractimpl] impl Test {
            pub fn bounds(left: u32, right: u32) -> (u32, u32)
                reads {}
                ensures { result.0 == left && result.1 == right }
            {
                let edges = RangeBounds(left, right);
                let a = edges.start_bound();
                let b = RangeBounds::end_bound(&edges);
                (a, b)
            }
        }"#;
    model(source);
    let wrong = rejected(&source.replace("(a, b)", "(b, a)"));
    assert!(wrong.contains("ensures"), "{wrong}");
}

#[test]
fn a_choice_with_an_opaque_response_preserves_the_local_void_sentinel() {
    // The exact Void test must survive a join with an opaque response,
    // regardless of what the external contract returns.
    let source = r#"
        #[contractclient(name = "FeedClient")]
        trait Feed { fn value(e: Env) -> Val; }
        #[contractimpl] impl Test {
            pub fn choose(e: Env, target: Address, local: bool, raw: Val) -> Option<Val>
                calls { FeedClient::new(&e, &target).value() }
                ensures { !local || (result.is_none() == raw.is_void()) }
            {
                let answer = FeedClient::new(&e, &target).value();
                Some(if local { raw } else { answer })
            }
        }"#;
    model(source);
    let wrong = rejected(&source.replace("if local { raw } else { answer }", "answer"));
    assert!(wrong.contains("ensures"), "{wrong}");
}
