# Parcel shipping estimates

Three parcels weigh 750 g, 1,001 g and 2,000 g. The carrier charges 125 cents
for each started kilogram **per parcel**. Rounding each parcel gives 1 + 2 + 2
units, so the quote is **625 cents**. Rounding the combined weight would
undercharge by 125 cents.

The [Rust SDK implementation](../../compiler/tests/host/guest/shipping/src/lib.rs)
prices each parcel in a loop. The [Rattle implementation](shipping.rt) uses
the same SDK interface with a fallible iterator and proof clauses. Both
reject a zero weight. The caller supplies the price. This example records
estimates, with no funds or payment calls involved.

## Run the example locally

Use this source checkout and the [compiler prerequisites](../../compiler/README.md#build-the-compiler).
Run `make compiler` at the repository root before entering this directory.
The demo also needs the [SDK test toolchain](../../compiler/tests/parity/)
and the locked Cargo dependencies. The commands below need no Stellar
account, network transaction or deployment.

```sh
cd examples/shipping
make demo
```

The demo runs Rattle and Z3, verifies the local Wasm matches a fresh compile
and registers those bytes in the SDK test host. A Rust-generated client
runs the same sequence against native Rust. Look for two passing tests and
the following lines.

```text
750 g + 1,001 g + 2,000 g = 5 billable units at 125 cents
Saved 625 cents. A 624-cent cap returned OverBudget. Latest is still 625 cents.
```

To inspect the individual checks, the interface and the saved proof, run
these commands in this directory. Inspection uses Stellar CLI.

```sh
make build VERBOSE=1
make inspect
make replay
```

The Wasm is `out/shipping.wasm`. Replay checks that file against
`out/proof/spec.json`. A changed artifact must fail replay.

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

The [paired tests](../../compiler/tests/parity/tests/apps/shipping.rs)
exercise the remaining behavior, including each error number, the maximum
four-parcel charge and isolation of two owners. Run `make test-parity` at
the repository root to compare both Wasm programs and the migrated version.
The rules do not establish a market price, off-chain delivery or a payment.
