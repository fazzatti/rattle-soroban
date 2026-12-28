# Stellar SDK lifecycle and budget checks

Run the two suites from the repository root with Rust 1.96.0 and Stellar
CLI 30.1.0. To use an existing checkout of
[`stellar/soroban-examples` at the pinned revision](https://github.com/stellar/soroban-examples/tree/2c482d3eafba836731fcde04569bf07aeac0aeaa),
set `STELLAR_EXAMPLES` to its absolute path.

```sh
SDK_TOOLCHAIN=1.96.0 make test-sdk-workspace
SDK_TOOLCHAIN=1.96.0 make test-ark
```

Each runner checks source hashes, builds optimized Wasm with Stellar CLI
and `build-sdk --unverified`, compares the bytes and decoded contract
specifications, and runs the modules on a local Soroban host. These SDK
checks do not establish a direct Rattle migration or prove the internals
of a library, verifier or token contract.

## Privacy pool

[The runner](run.sh) builds the verifier before its caller and stages
each prerequisite at the path required by `contractimport!`. Four
[pinned files](SHA256SUMS) contribute guest code. The fifth, the upstream
Rust test, stays outside Cargo's input directory. [The fixture reader](fixtures.py)
extracts its literal inputs and serializes them in the example's wire
format. A missing field or a changed digest stops the run. The Wasm
and input digests are in `target/stellar/workspace/sha256.txt`.

[The host tests](host.rs) register the original pool and verifier Wasm
and a Stellar asset contract in a fresh environment for each pair.
They retain the default budget and use **1,000,000,000 raw token units**
per transfer. An unsigned administrator call must fail. Later calls use
mock authorization to inspect the requested accounts and arguments.

- Before funding, the asset contract's code 10 must reach the client as
  `InvokeError::Contract(10)`. A funded deposit returns index 0. Check
  the authorization tree, transfer event, balances and commitment root.
- The pool rejects missing configuration, an incorrect association root
  and the published mismatched tree input. The matching input must
  complete withdrawal through the deployed verifier, return an empty
  message vector and record exactly one nullifier.
- A second withdrawal first reports insufficient balance. Replenishing
  the same pool exposes the duplicate-nullifier rejection. The recipient
  receives no additional tokens.

**Controlled ledger state** is a separate rollback test. The normal
constructor sets depth 20. The fixture seeds a full depth-zero tree
through SDK test utilities so a real funded deposit reaches the capacity
check after requesting a transfer. The typed error must be
`PoolError::TreeAtCapacity` (5). Both balances and the previous tree
must remain intact, with no committed transfer event.

## Arkworks import

[The Arkworks runner](../ark/run.sh) records the reference and SDK
measurements in `target/stellar/ark/budget.csv` after checking equality.
[The host test](../ark/host.rs) distinguishes three outcomes.

| Input | Standard CPU allowance | Local diagnostic allowance of one billion instructions |
| --- | --- | --- |
| Published generators | CPU limit exceeded | `false` |
| Published identity | CPU limit exceeded | `true` |
| Wrong outer tag or empty fixed-width fields | `WasmVm/InvalidAction` | `WasmVm/InvalidAction` |

Both malformed arguments must fail below the standard CPU allowance.
The diagnostic allowance applies only to this local comparison. It
does not change the network budget.
