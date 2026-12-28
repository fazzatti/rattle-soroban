# Five laps and a personal best

A runner records five lap times in milliseconds. The result is the
**middle time** when sorted. One slow lap and one unusually fast lap
cannot set a record on their own. Every value must be positive when
saving a result. Ties leave the previous record in place.

| Call | Result | Side effects |
| --- | --- | --- |
| `middle(58000, 60000, 57000, 92000, 61000)` | `60000` | None. This calculation also accepts zero. |
| `record(runner, 58000, 60000, 57000, 92000, 61000)` | `60000` on the first authorized submission | Writes a persistent `u32` under the runner’s address and emits `best` with the runner as a topic and `60000` as data. |
| `record` with one zero | Contract error 1 | The previous entry survives. |
| `record` with a median of `60000` or higher | Contract error 2 | The previous entry survives. |
| `best(runner)` | `Some(60000)`, or `None` for another runner with no record | Public read. |

## Run the local demo

Use the [compiler prerequisites](../../compiler/README.md#build-the-compiler),
Stellar CLI 30.1.0 and Rust 1.96.0 with `wasm32v1-none`. From this directory
in the source checkout, run

```sh
rustup toolchain install 1.96.0 --profile minimal --target wasm32v1-none
make demo
make inspect
make replay
```

`make demo` builds five artifacts, compares the SDK declarations
and registers the guests in independent local Soroban hosts. Look for
a first record of 60,000 ms, rejected changes and a new record of
59,000 ms. The two Rust strategies each run against `out/pace.wasm`
and against their own migrated versions, `out/port-sort.wasm` and
`out/port-rank.wasm`. The four comparisons cover 1,072 calls, including
40 rejections. The host checks 1,456 additional invalid inputs.
Compare `rank,middle,true` in `out/invocations.csv` and `out/costs.csv`.
The first contains paired calls. The second groups host charges by
cost type. Use `cpu` for the invocation. Filter on `meter=sdk` to match
`sdk_cpu` including post-invocation ledger entry checks, and
`meter=simulation` to match the recording simulation’s CPU. Each meter
covers the same calls. See the [resource guide](../../compiler/tests/parity/#read-resource-measurements)
for direct CPU, memory, ledger, rent and fee estimates. `out/sizes.csv`
lists both module sizes for each comparison. `out/arguments.csv` covers
malformed inputs. The measurements use the pinned local host.
Check the exact files against `out/sha256.txt`.

The demo runs Cargo on the included project. It can download dependencies
and execute build scripts. The commands do not deploy, sign or submit
transactions and need no Stellar identity. The runner supplies the times.
Authorization proves who made the submission. This demo has no independent
timer or expiry policy. Use fresh local state or plan a migration if an
older version used address keys for a different value type.

## Two ways to build

[The Rust SDK version](rust/src/lib.rs) uses Rust 2024, `NonZeroU32`, a
let chain, array methods and a [generic helper crate](rust/rank/src/lib.rs).
The default Cargo feature sorts the samples. With default features disabled
it counts values strictly above and below each candidate. Try the
[local compiler](../../README.md#build-locally) on this trusted workspace.

```sh
RUSTUP_TOOLCHAIN=1.96.0 rattle-soroban build-sdk rust/Cargo.toml --package laps --unverified -o out/sort.wasm
RUSTUP_TOOLCHAIN=1.96.0 rattle-soroban build-sdk rust/Cargo.toml --package laps --no-default-features --unverified --expect-spec out/sort.wasm -o out/rank.wasm
```

Both commands run the real Rust toolchain. Expect different bytes with
the same three public functions, contract errors and event schema. These
two SDK artifacts have no Rattle proofs. The demo also migrates each
feature selection separately. Those two ports compile directly to Wasm
with `--unverified`. Their ABI, behavior and costs are checked on the
same inputs. Only `pace.wasm` carries a proof bundle.

[The Rattle version](pace.rt) uses the same public interface. It discards
the lowest and highest of the first four times and inserts the fifth among
the remaining two. Build just this version with

```sh
make build
make replay
```

The `ensures` clauses require at least three inputs on each side of the
answer, counting equality on both sides. This identifies the median even
when all five times match. Other rules check authorization, the storage
key, strict improvement, zero rejection and the event.

`make replay` checks `out/proof/spec.json` against `out/pace.wasm`.
A separate [instruction-level proof](../../compiler/tests/compiler_proofs/pace.rs)
checks all three exports with symbolic inputs, malformed words and failures
at each of six host calls. The paired host tests separately check rollback
and the authorization tree. See the [proof assumptions](../../compiler/tests/compiler_proofs/).
