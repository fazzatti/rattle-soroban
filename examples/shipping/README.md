# Parcel shipping estimates

Three parcels weigh 750 g, 1,001 g and 2,000 g. The carrier charges 125 cents
for each started kilogram **per parcel**. Rounding each parcel gives 1 + 2 + 2
units, so the quote is **625 cents**. Rounding the combined weight would
undercharge by 125 cents.

[`shipping.rt`](shipping.rt) uses a fallible iterator. It rejects a zero
weight. The caller supplies the price. The contract stores estimates and
never moves funds.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build shipping.rt --smt-dir "$work/shipping" -o "$work/shipping.wasm"
rattle-soroban verify "$work/shipping/spec.json" "$work/shipping.wasm"
```

## Use the client

The following calls use the SDK client generated in the
[native test](../../compiler/tests/host/tests/native/mod.rs). Here `e`
is the test environment, `owner` is a generated account and `guest`
is the client registered against the local Wasm.

```rust
let weights = soroban_sdk::vec![&e, 750u32, 1001, 2000];
assert_eq!(guest.units(&1001), 2);
assert_eq!(guest.quote(&weights, &125, &None), 625);
e.mock_all_auths();
assert_eq!(guest.save(&owner, &weights, &125, &Some(625)), 625);
assert_eq!(guest.latest(&owner), Some(625));
```

`mock_all_auths` is a test-host convenience. `save` requires the owner's
authorization. The [entry-point test](../../compiler/tests/host/tests/entrypoints/mod.rs)
also tries the save without authorization and checks that no entry appears.

| Operation | Result and state |
| --- | --- |
| `units(grams)` | Rounds up in whole kilograms. Zero grams gives zero. Even `u32::MAX` fits in 4,294,968 units. |
| `quote(weights, rate, budget)` | Returns cents as `u64`. `None` leaves the estimate uncapped. An exact cap succeeds. No storage access. |
| `save(owner, weights, rate, budget)` | Writes the successful quote to the owner's bare `Address` key in persistent storage. Another successful save replaces it. |
| `latest(owner)` | Returns `None` before the first save, then the last saved amount. Anyone can read it. There is no TTL extension here. |

Empty batches and batches over four return `BatchSize` (1). A zero rate
returns `ZeroRate` (3). Any zero weight returns `ZeroWeight` (2).
A total above the cap returns `OverBudget` (4). A failed save preserves
the previous value. Treat the address key and `u64` encoding as part of
the contract's storage schema if you extend this example.

## Check the reasoning

The `units` postconditions establish that the rounded weight covers the
input with less than a kilogram to spare. `quote` checks the batch length
before its `#[bounded(4)]` traversal. Its rules cover batch and rate failures,
positivity and the cap on successful results. `save` declares the owner
and storage key and ties the saved value to the return. `latest` declares
the read and its exact result.

The rules do not establish a market price, off-chain delivery or a payment.
