use super::*;
use soroban_sdk::{vec, Error, Vec};

fn shipping() -> Pair {
    let (p, []) = example("shipping", |g, wasm, _| {
        g.register(&g.address.clone(), wasm, ());
        []
    });
    p
}

#[test]
fn round_per_parcel_before_charging_the_rate() {
    let p = shipping();
    for grams in [0u32, 1, 999, 1000, 1001, 2000, u32::MAX] {
        let units = grams / 1000 + u32::from(grams % 1000 != 0);
        p.returns("units", (grams,), units);
    }
    for grams in [&[1u32][..], &[1, 999], &[750, 1001, 2000], &[u32::MAX; 4]] {
        for rate in [1u32, 125, u32::MAX] {
            let cents = grams
                .iter()
                .map(|&n| u64::from(n).div_ceil(1000))
                .sum::<u64>()
                * u64::from(rate);
            let batch = Vec::from_slice(p.env(), grams);
            p.returns("quote", (&batch, rate, None::<u64>), cents);
            p.returns("quote", (&batch, rate, Some(cents)), cents);
            assert_eq!(
                p.compare("quote", (&batch, rate, Some(cents - 1))),
                Err(Error::from_contract_error(4))
            );
        }
    }
}

#[test]
fn reject_bad_orders_before_persisting_an_estimate() {
    let p = shipping();
    let e = p.env();
    let owner = Address::generate(e);
    let other = Address::generate(e);
    let weights = vec![e, 750u32, 1001, 2000];
    p.returns("latest", (&owner,), None::<u64>);
    p.returns("save", (&owner, &weights, 125u32, Some(625u64)), 625u64);
    assert_eq!(e.auths()[0].0, owner);
    unsigned(&p);
    p.rejects("save", (&owner, &weights, 10u32, None::<u64>));
    record_auth(&p);
    for (weights, rate, cap, code) in [
        (Vec::new(e), 125u32, None, 1),
        (vec![e, 1u32, 2, 3, 4, 5], 125, None, 1),
        (vec![e, 7u32, 0], 125, None, 2),
        (weights.clone(), 0, None, 3),
        (weights.clone(), 125, Some(624u64), 4),
    ] {
        assert_eq!(
            p.compare("save", (&owner, weights, rate, cap)),
            Err(Error::from_contract_error(code))
        );
        p.returns("latest", (&owner,), Some(625u64));
        p.returns("latest", (&other,), None::<u64>);
    }
    p.returns("save", (&owner, weights, 10u32, None::<u64>), 50u64);
    p.returns("latest", (&owner,), Some(50u64));
}
