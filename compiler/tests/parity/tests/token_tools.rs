//! Exercise the SDK's metadata key and every standard event representation.
use super::Pair;
use soroban_sdk::{
    testutils::{Address as _, MuxedAddress as _},
    Address, MuxedAddress, String,
};

#[test]
fn metadata_changes_preserve_the_name_and_require_the_expected_precision() {
    let p = Pair::new("token_tools");
    let details = |n: u32| {
        p.returns(
            "details",
            (),
            (
                String::from_str(p.env(), "Carbon Units"),
                String::from_str(p.env(), "UNIT"),
                n,
            ),
        );
    };
    let mut previous = 6u32;
    details(previous);
    for next in [18u32, 19, u32::MAX, 0, 2] {
        p.rejects("format", (previous + 1, next));
        if next > 18 {
            p.rejects("format", (previous, next));
        } else {
            p.returns("format", (previous, next), next);
            previous = next;
        }
        details(previous);
    }
}

#[test]
fn vector_map_and_single_value_token_events_match_topic_for_topic() {
    let p = Pair::new("token_tools");
    let from = Address::generate(p.env());
    let to = Address::from_str(
        p.env(),
        "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
    );
    for amount in [0i128, 1, 1 << 75, i128::MAX] {
        p.returns("amounts", (&from, &to, amount), ());
        p.returns("approval", (&from, &to, amount, u32::MAX), ());
        p.returns("routed", (&from, &to, amount), ());
        p.returns("routed", (&from, MuxedAddress::new(&to, 17), amount), ());
    }
}
