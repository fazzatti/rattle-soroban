# Compare Rust and Rattle contracts

`make test-parity` compiles each contract twice, runs both Wasm files in
separate Stellar hosts and checks the same calls against both. It repeats
the comparisons on the output of `rattle-soroban migrate`.

Start with [Rust](arithmetic/lib.rs), [Rattle](arithmetic/contract.rt)
and [the tests](tests/arithmetic.rs) for a small example. The [RWA](tests/apps/rwa.rs)
and [vault](tests/apps/vault.rs) tests exercise multiple contracts,
authorization and balances over a sequence of calls.

## Run the suite

Use the [compiler build requirements](../../README.md#build-the-compiler)
and [Stellar CLI](https://developers.stellar.org/docs/tools/cli/install-cli)
30.1.0. The Rust SDK guests use Rust 1.96.0 with `wasm32v1-none`. From the
repository root, prepare the SDK toolchain once.

```sh
rustup toolchain install 1.96.0 --profile minimal --target wasm32v1-none
stellar --version
```

Run the comparison. This uses the Rust toolchain selected for the compiler
and sets a separate toolchain for the SDK builds.

```sh
SDK_TOOLCHAIN=1.96.0 make test-parity
```

The first run can download build inputs. No keys, funded account, RPC or
network submission are involved. With dependencies and the prover already
cached, set `CARGO_NET_OFFLINE=true` to run Cargo offline.

To repeat one scenario using the last successful builds, run this command.
Run the full suite again after changing a guest or the compiler.

```sh
CARGO_TARGET_DIR="$PWD/target/host" cargo +1.96.0 test --locked \
  --manifest-path compiler/tests/host/Cargo.toml --features parity \
  --test parity -- --exact arithmetic::signed_remainder_follows_the_dividend
```

## What must agree

The [runner](run.sh) builds 31 focused contract pairs and the eight
[example modules](../host/public.tsv). The current set exercises 413
callable exports, including the custom account callback. Constructors
run during registration. The [failed creation cases](../host/tests/support/creation.rs)
check rollback and a retry at the same address for missing inputs, an
unknown asset, a vault offset of 11 and oversized NFT metadata.

| Check | How a mismatch is detected |
| --- | --- |
| Focused pairs | Each pair has two complete sources, `lib.rs` and `contract.rt`. A [syntax check](tests/catalog.rs) removes annotations and compares the printed Rust trees to isolate compiler differences on identical code. |
| Applications | [Standalone Rust SDK crates](../host/guest/) and the [public examples](../../../examples/) implement the same interfaces separately. Their bodies can differ. Neither build generates the other’s implementation. |
| Build | Stellar CLI 30.1.0 optimizes the reference after Rust builds it with SDK 30.1.0 and overflow checks. Each annotated Rattle build must pass both proofs and have the same bytes as its own unverified build. Supplying one binary for both languages is an error. |
| Interface | Sorted `contractspecv0` entries must agree, including names, types, error codes, events and documentation. |
| Metadata | Check the protocol requirement and all contract metadata. Exclude only Rust's generated `rsver`, `rssdkver` and `cliver` build versions. |
| Invocation | Both guests receive the same XDR arguments. Compare the full return value or host error. Most tests also check an explicit expectation or a separate state model. |
| State | Compare the complete test ledger and lifetimes, all recorded authorizations and event history, including failed events. This catches changes that survive a nested failure. |
| Simulation | On each pre-call snapshot, run the host's [transaction simulation](tests/simulation.rs) with the same seed. Compare outcomes, authorization, read-only, read-write and restored keys, proposed ledger changes, lifetimes, transaction sizes and emitted events. |
| Invalid inputs | Starting from a successful simulation, change one argument at a time. Match the precise error, authorization and footprint for missing or extra arguments, incompatible types and incorrect fixed byte lengths. |
| Resources | Compare entry counts, read and write bytes and event sizes. Every direct call, including a rejection, must stay within Rust’s measured CPU and memory. Each simulation has its own CPU comparison, including on malformed inputs. |
| Migration | Compare the generated `.rt` files to the same Rust guests. They build with `--unverified` in this pass because generated code can need manual bounds or specifications. |

The [host comparison](tests/main.rs) substitutes the original guest code
identity in each ledger and the old executable in upgrade events. It
retains code lifetimes, replacement hashes, contract data and the identities
of unrelated programs. The simulator matches each original code key to
the corresponding program. It excludes the original code’s rent size and
normalizes that program’s key hash for lifetime changes. Other entries retain
their rent sizes, exact contents and lifetime data. Instance fields share one ledger entry.
Comparing footprints alone cannot identify every instance-field read.

Recording mode asks which signatures are needed. The direct calls also
test [missing and mismatched approvals](tests/access.rs) and
[signed credentials, tampering and replay](tests/account.rs).
A simulation can succeed when a direct call lacks the required signature.
Two [controls](tests/controls.rs) keep that signature missing and change
only the value written or the event payload after authorization. Comparing
the proposed transaction catches both differences.

The [argument checks](tests/arguments.rs) read the Rust contract specification.
They cover every directly callable method. For each argument, the
[tag checks](tests/arguments/tags.rs) try every incompatible public value
type. They include small and object encodings of wide integers, short and
long symbols, account, contract and muxed addresses. They also try wrong
lengths for fixed byte arrays. A `Val` accepts any tag, and `None` is valid
for an `Option`. Ledger-only XDR entries are outside this set. The host invokes `__check_auth` itself, so that callback uses the
signed account tests instead. Each case starts from the same state as a
working call. A failed simulation cannot change later tests.

A [second set of inputs](tests/arguments/shapes.rs) preserves the outer map
or vector while changing a nested value or length. Each edit starts from
the same working argument. The test visits the first eight entries of each
container down to three levels. It checks both acceptance and rejection
against Rust. For example, a tuple with the wrong arity fails in the host,
while a vector can carry an invalid element until the contract reads it.

The [negative controls](tests/controls.rs) change one observation at a time.
For example, reading another absent key can preserve the return value,
ledger contents and access counts. The footprint comparison must still fail.
[Seeded sequences](tests/sequences.rs) check arithmetic and state transitions
against independent expected values. The same seed reproduces each sequence.

## Compare Stellar’s own examples

This suite uses [14 contracts from Stellar](https://github.com/stellar/soroban-examples/tree/2c482d3eafba836731fcde04569bf07aeac0aeaa)
as independent inputs. A change to our fixtures cannot change what those
contracts do. Use the same [toolchains](#run-the-suite), plus `curl` and
`shasum`. Run from the repository root.

```sh
SDK_TOOLCHAIN=1.96.0 make test-stellar
```

To run without fetching source files, point `STELLAR_EXAMPLES` at that
revision and cache the compiler and Cargo dependencies first.

```sh
STELLAR_EXAMPLES=/path/to/soroban-examples CARGO_NET_OFFLINE=true \
  SDK_TOOLCHAIN=1.96.0 make test-stellar
```

The [runner](stellar/run.sh) checks [each source digest](stellar/SHA256SUMS)
and supplies a clean Cargo workspace with the same pinned SDK and release
profile as the paired tests. It ignores upstream manifests and build scripts.
It compiles the original Rust files, runs `migrate` and builds the generated
`.rt` files with `--unverified`. The upstream examples have no Rattle proof
rules. A passing run establishes agreement on the tested cases. It gives
no formal guarantee about other calls.

| Cases | What the tests check |
| --- | --- |
| [Storage and events](tests/stellar/basics.rs) | Per-user counters, contract errors, event contents, ledger types and lifetime changes. |
| [Custom types](tests/stellar/types.rs) | Tuple structs, nested enum payloads, integer limits, options and byte arrays. |
| [Asset transfers](tests/stellar/assets.rs) | Refunds, rollback on a failed second transfer, offer prices, time locks and mint quotas across ledger epochs. |
| [Contract account](tests/stellar/account.rs) | A signed invocation through the account callback, a changed amount and nonce reuse. |

All 58 callable exports must succeed at least once. The host supplies
`__check_auth`. The other 57 exports also receive invalid argument probes.
The [reports](#read-the-output) for this suite appear under
`target/stellar/latest/` alongside the migrated files in `source/`.
They have no proof directory or SDK method catalog.

## SDK method inventory

The suite measures **523 of 572 public SDK methods (91.4%)**. It counts a
method once, even if several contracts call it. The denominator comes
from [fresh rustdoc output](tests/catalog/public.rs) for the locked
`soroban-sdk` 30.1.0 package and `wasm32v1-none` target.

The inventory includes nondeprecated inherent methods on documented
structures, enums, unions and type aliases. It includes generated methods
and re-exports. It excludes trait implementations, free functions, macros,
internal modules and raw XDR bindings. The remaining 49 methods include
36 functions that return specification bytes and 13 low-level `Val` methods.
Open `target/parity/public.txt` to see each method and its example. A dash
marks an untested method.

Two independent checks protect this count.

1. The [source scan](tests/catalog.rs) accounts for all [438 core methods](catalog.txt)
   on 40 types, including the numeric and fixed-width SDK wrappers.
   `BytesBuffer.as_slice` is reachable through `Bytes::to_buffer` but has
   no public type page. The rustdoc count therefore includes 437 of these.
2. The [additional entries](generated.txt) cover 56 token client methods,
   27 argument builders and three `Val` predicates. The [treasury](tokens/contract.rt)
   calls the host’s Stellar Asset Contract. The [payload tests](tests/payloads.rs)
   check the encoded field order, multiplexed addresses and signatures.

For every counted method the suite finds the call in both sources, checks
the [resolved receiver in Rust’s intermediate representation](tests/catalog/mir.rs)
and requires a successful paired invocation of that entry point. A changed
SDK inventory, a lost example or an unexercised export fails the run.
This is a method count. It cannot establish which branches, type arguments
or possible transactions will behave identically. Check the
[porting limits](../../compatibility.md) for your use case.

## Read the output

After a successful run, open `target/parity/`. The `migrated/` directory
contains the results of the migration pass. A failed run leaves the last
successful reports in place.

| File | Contents |
| --- | --- |
| `invocations.csv` | One row per call, including expected failures. Columns starting with `rust_` and `rattle_` refer to the same inputs. |
| `arguments.csv` | Per-method counts for invalid types, lengths and argument counts, reported separately from direct calls. |
| `shapes.csv` | Accepted and rejected simulations after editing fields, lengths and collection elements. Totals include each independent fixture. |
| `sizes.csv` | Wasm byte counts for each guest. Some Rattle modules are larger. |
| `catalog.txt` | Core methods extracted from the installed SDK source. |
| `public.txt` | Every counted rustdoc method and its matching contract entry point, including gaps. |
| `sha256.txt` | Digests of both sets of Wasm files. |
| `pairs.tsv` | Contract names paired with their original and migrated source paths. |
| `proofs/<guest>/` | Proof inputs and queries for the annotated builds. |

The [measurements](tests/metrics.rs) use local host instruction units and
metered memory bytes. Simulation CPU includes transaction preparation.
These budgets are specific to the pinned SDK and guest profiles. They
cannot predict fees, network latency or performance on other inputs.
An equal result and a lower cost on one input say nothing about other paths.

## Add a pair

1. Add a guest directory with `Cargo.toml`, `lib.rs` and `contract.rt`.
   Follow the [journal](journal/) layout and register the crate in the
   [guest workspace](Cargo.toml). Update the workspace lockfile.
2. Keep executable expressions identical. Put contracts and proof clauses
   in `contract.rt` and add a [compiler proof test](../parity_cases.rs).
3. Add named scenarios in `tests/` and register the module in
   [the test harness](tests/main.rs). Exercise every export successfully.
   Include rejected calls, recovery, boundary values and state after failure.
4. If the guest covers a previously missing SDK method, update the
   [witness map](catalog.txt). Recheck this guide and the [compatibility
   table](../../compatibility.md).
5. Run `make test-parity` and [the relevant compiler and host suites](../README.md).
   Investigate any difference before changing expected behavior.
