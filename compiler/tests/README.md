# Testing the compiler

Run these commands from the repository root after [setting up the compiler](../README.md#build-the-compiler). Local suites need no signing keys or RPC server. Deployment is a separate, explicit step in the [Testnet guides](../../examples/).

For feature coverage, use the [Stellar compatibility guide](../compatibility.md).
These measurements describe the code, interfaces and execution paths tested.

| Goal | Command | What a pass establishes |
| --- | --- | --- |
| Check the compiler | `make test` | CLI, diagnostics, proof acceptance and rejection, Wasm execution and replay tests pass. |
| Measure compiler coverage | `make coverage` | LLVM reports 100% of compiler source lines and functions executed by the instrumented suite. |
| Compare with Rust | `SDK_TOOLCHAIN=1.96.0 make test-parity` | Verified guests and migrated inputs agree with independently compiled Rust Wasm on the [comparison suite](parity/). |
| Port Stellar’s examples | `SDK_TOOLCHAIN=1.96.0 make test-stellar` | [Original SDK examples](parity/#compare-stellars-own-examples) and their unverified ports match on calls, errors, state, simulation and resource checks. |
| Exercise the protocol | `make test-host` | Compiled Wasm runs inside the pinned Stellar SDK host, including three upgrades with existing state. |
| Compare independent applications | `OZ_SOURCE=/path/to/stellar-contracts make test-openzeppelin` | The RWA, vault and collectible match the pinned OpenZeppelin contracts on the [direct comparisons](#contracts-implemented-in-rattle). |
| Check generated clients | `OZ_WASM=/path/to/wasm make test-openzeppelin-clients` | Generated Rattle clients call all 60 original modules and preserve their interfaces. |
| Exercise the CLI plugin | `make test-plugin` | Stellar finds `stellar-rattle` and runs the project, migration and verification commands. |
| Check installation and documentation | `make test-release` | Python 3 checks install links and example commands. Shell tests simulate downloads and reject missing or altered files. |
| Check the standalone package | `make package` | A clean home directory can build, reject, replay and generate a client using the single executable. |

## Editor and language server

[Source analysis tests](analysis.rs) call `rattle_soroban::check_source`
with the compiler’s normal parser and type checker. They also check that
`analyze_source` returns unambiguous storage types, numeric events and
ordered external call results, and that `host_functions` excludes test
imports. Neither analysis nor editor completion emits Wasm or runs proofs.
A deliberately false postcondition still type-checks.

The [editor tests](../../editor/tests/) cover the language protocol,
incomplete buffers, storage and event suggestions, independent folding,
the bundled WebAssembly server and installation in a real VS Code host.
The native server and the compiler have separate coverage reports.

## Reusable conditions

The [condition tests](typed/conditions.rs) expand the two `read_count`
bindings in the [counter](../../examples/verified-counter/counter.rt).
They compare Wasm byte for byte, compare the Rattle proof inputs and
check both sets of rules against the Wasm. A broken return value must yield the
same counterexample. Other cases cover parameter scope, frame conflicts,
signer identity and call numbering. The [build tests](typed_build.rs)
replay saved proofs and check the two source locations on rejection.
The [guide tests](guides.rs) compare the printed reports with the excerpts
for `get` and `increment`. They also run the [rewards tutorial](../soroban.md#combine-shared-rules-with-a-local-guarantee)
and check that a smaller bonus marks only the local postcondition as broken.

Run `cargo test --locked --test typed typed::conditions` for the focused
front-end and Wasm checks. Run `cargo test --locked --test typed_build group`
after `make compiler` to include the local Rattle prover and replay.

## Per-function verification

[Function tests](function.rs) compare the full module with the one used for a
selected entry. They exercise calls through helpers, other public entries,
external boundaries, failed grouped conditions and branch and loop coverage.
A passing entry beside a broken one must verify alone. The full check must
still reject the file. Neither check may publish partial proof artifacts.

After `make compiler`, run `cargo test --locked --test function -- --test-threads=1`.
The [plugin tests](../../plugin/tests/run.sh) also check source discovery
with `--function` and the [package test](package.sh) runs a grouped proof
using the single-file executable.

## Compiler coverage

The coverage target needs [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and the matching `llvm-tools-preview` component. It runs the full compiler tests serially so local Rattle instances do not compete for resources. The Rust compiler and prover must be usable from this shell.

```sh
make compiler
make coverage
```

The coverage build reuses `target/prover` through a link. If the check finds a stale copy under `target/llvm-cov-target/prover`, move that directory aside and run `make coverage` again.

Read the `TOTAL` row. The gate fails below 100% for **lines** or **functions**. LLVM regions are a separate metric and include individual expressions, such as error propagation with `?`. The gate covers the compiler's Rust crate. It does not measure the separate SDK test workspace, shell scripts, bundled upstream binaries, every branch or the completeness of any specification.

[`protocol.rs`](protocol.rs) checks every production import against the upstream macro and round-trips all 26 type discriminants and six spec entry kinds. [`capabilities.rs`](capabilities.rs) builds complete modules with both proof checks, compares their bytes to unverified builds and checks for saved queries. [Negative tests](typed/) exercise malformed declarations, arithmetic, storage aliases, guard coverage and effect mismatches.

The [example rule tests](example_rules.rs) change a function body in memory while keeping its specification intact. They require the modified code to compile and the Wasm check to reject it. The cases cover diverting a vault deposit, issuing shares for a zero deposit, issuing one extra share for a positive deposit, using the wrong royalty denominator and violating recovery approvals or spending limits.

The [SDK syntax tests](sdk_syntax/) cover declarations, host handles,
storage type inference, update callbacks and error messages. The
[guide tests](guides.rs) extract five contracts from the language guide
and run a verified build for each. The [numeric fixtures](fixtures/legacy/)
preserve the original language and an upgrade path for the counter.

## Compare compiled contracts

The [Rust and Rattle suite](parity/) uses two Wasm builds for each pair.
It checks the published interface, results, failures, rollback, authorization,
events and ledger entries. Transaction simulation also compares the actual
keys requested, including reads that leave the final ledger unchanged.
It checks proposed writes and events even when a missing signature blocks
the direct call. The runner compares costs for successful and rejected
calls, probes malformed and nested arguments, and records each module’s size.

For this suite, prepare the [SDK toolchain and Stellar CLI](parity/#run-the-suite).
The [catalog](parity/catalog.txt) tracks the public method inventory separately
from compiler coverage, host imports and compatibility with an application.

## Stellar SDK host

The [test workspace](host/Cargo.toml) has its own lockfile. It uses the SDK's test utilities, which require newer Rust than the compiler. This keeps the runtime and test dependencies separate. A tested setup uses Rust 1.88.0 for the compiler and 1.96.0 for the SDK tests.

```sh
RUSTUP_TOOLCHAIN=1.96.0 make test-host
```

The SDK host runs the Wasm compiled from the examples. It provides contract storage, authorization trees, events, rollback and a Stellar Asset Contract. Some success cases use the host's authorization recorder. Explicit missing and mismatched authorization cases test rejection.

The [native comparison](host/tests/native/) uses the eight
[standalone Rust SDK projects](host/guest/). The [host build script](host/build.rs)
embeds their Rust code into the test crate. For two smaller compiler
fixtures, [storage](fixtures/sdk_storage.rt) and [releases](fixtures/sdk_releases.rt),
it removes proof annotations. The [Wasm comparison](parity/) builds the
eight Rust SDK projects directly with Stellar CLI.

The [storage tests](host/tests/sdk/) cover key shapes, TTL, closures,
failed updates and mutable collections. A [counter upgrade](host/tests/native/)
installs new Wasm without running a second constructor.

### Check an upgrade

`make test-host` checks the [three frozen Wasm fixtures](fixtures/upgrades/)
against their SHA-256 digests before running the upgrades. The fixtures are the
RWA, vault and collectible binaries checked against Stellar Testnet on
2026-12-20. Keeping the original bytes prevents a new compiler from silently
changing both sides of an upgrade test. The host creates its own ledger
state with each old binary, so the tests run even after a Testnet reset.

To check another compatible version, save its `target/parity/rattle`
directory before rebuilding. Point `RATTLE_PREVIOUS_WASM` at that directory.
It must contain distinct versions of `example_rwa.wasm`, `example_vault.wasm`
and `example_collectible.wasm`. To run just the three upgrade tests, use

```sh
RATTLE_PREVIOUS_WASM=/path/to/previous/wasm CARGO_TARGET_DIR="$PWD/target/host" \
  cargo +1.96.0 test --locked --manifest-path compiler/tests/host/Cargo.toml \
  --features upgrades --test examples -- upgrades::
```

The [upgrade tests](host/tests/upgrades/) create state with the supplied
binaries. They replace the code in the SDK host and use the same contract
IDs to accept an admin transfer, spend an allowance, redeem existing shares
and transfer an approved NFT. These checks assume compatible prior interfaces.
They never upgrade an instance on a network.

### Runtime inventory

Two checks measure different parts of the runtime.

- **200 host operations.** The [runner](host.sh) compares the upstream production catalog with the operations exercised by [Wasm probes](host/tests/protocol.rs). It records a call after a successful return, a checked `fail_with_error` or a successful [delegated account check](host/tests/probe/delegates.rs). The probes use `--unverified` for raw operations such as direct linear-memory access. This checks the calling convention, including [signatures](host/tests/probe/signatures.rs), [curve operations](host/tests/probe/curves.rs) and [Poseidon permutations](host/tests/probe/permutations.rs). It does not imply proof support for every raw function.
- **125 example entry points.** The [example suite](host/tests/entrypoints/) reads the public interface of each of the eight working modules, including constructors. It requires a successful host return for every listed method on the right contract. Failed or rolled-back calls do not count. The intentionally rejected examples have separate negative tests.

| Capability | Contracts and tests |
| --- | --- |
| Values, tagged integers, checked arithmetic | [Built-in values](host/tests/values.rs), [integers](host/tests/integers.rs), [checked calls](host/tests/checked.rs) |
| Error propagation, local recovery and rollback | [Service](fixtures/fallible.rt), [fallible client](fixtures/fallible_client.rt), [SDK tests](host/tests/fallible.rs) |
| Iteration, TTL, ledger settings, XDR, PRNG and ECDSA | [Host operations](host/tests/services/), [iteration](fixtures/iteration.rt), [ledger services](fixtures/lifecycle.rt) |
| Ownership, roles, upgrades, deployment and migration | [Control](fixtures/control.rt), [migration](fixtures/migration.rt), [lifecycle](host/tests/lifecycle/) |
| Shared executable references | [Publisher](fixtures/executable_refs.rt), [tag updates and subscribers](host/tests/releases/) |
| Accounts, signatures, thresholds, spending and recovery | [Account](fixtures/account.rt), [wallet](fixtures/wallet.rt), [wallet tests](host/tests/wallet/) |
| Delegated authorization and fee forwarding | [Delegation](host/tests/delegation/), [forwarder](fixtures/forwarder.rt) |
| Voting, timelocks, airdrops, vesting and asset administration | [Governance](fixtures/governance.rt), [distribution](fixtures/distribution.rt), [vesting](fixtures/vesting.rt), [operations](host/tests/operations/) |
| Identity, compliance and regulated transfers | [RWA](host/tests/rwa/), [registry](fixtures/registry_client.rt), [regulated asset](fixtures/regulated.rt) |
| Shares, deposits, delegated redemptions and rounding | [Vault](host/tests/vault/) |
| NFT ownership, enumeration, approvals and royalties | [Collectible](host/tests/collectible/) |
| Time, invoices and muxed payments | [Payments](host/tests/payments/), [receipt checks](host/tests/settlement/) |
| External verification boundary | [Private transfer fixture](fixtures/private_transfer.rt) delegates proof acceptance to another contract. It does not implement a confidential token system. |

## OpenZeppelin contracts

Use [OpenZeppelin Stellar Contracts at `2aedba5`](https://github.com/OpenZeppelin/stellar-contracts/tree/2aedba571991ca2f13056146ef51ab73bb46f58d) as the reference. The upstream examples build with their own lockfile and SDK 30.0.0.
The local comparison host and independent Rust applications use SDK 30.1.0.
The test pins the reference interface and checks that each method is reached.

Use Stellar CLI 30.1.0 and Rust 1.96.0 with the `wasm32v1-none` target.
For the three applications, start in this repository and point
`OZ_SOURCE` at a local checkout of the pinned revision.

```sh
export RUSTUP_TOOLCHAIN=1.88.0 HOST_TOOLCHAIN=1.96.0
OZ_SOURCE=/path/to/stellar-contracts make test-openzeppelin
```

To reuse prebuilt Wasm or test all generated clients, build the full
upstream workspace once.

1. From the OpenZeppelin checkout, choose a fresh output directory and build the contracts.

   ```sh
   export OZ_WASM="$(mktemp -d)"
   RUSTUP_TOOLCHAIN=1.96.0 stellar contract build --locked --out-dir "$OZ_WASM"
   ```

2. In the same shell, return to this repository. Use `OZ_WASM` on its own so the runner reuses those binaries.

   ```sh
   make test-openzeppelin
   make test-openzeppelin-clients
   ```

The [runner](openzeppelin.sh) reads local Wasm and skips library crates.
It writes test contracts to a temporary directory. No keys or deployments
are involved.

### Contracts implemented in Rattle

`make test-openzeppelin` builds the RWA, policy, vault and collectible
with verification enabled. The [interface tests](interfaces.rs) check
method names, parameters, return types, constructors, event schemas,
types and error codes. The collectible has six extra operations for batch
minting and royalties.

The [direct comparisons](host/tests/openzeppelin/ports.rs) deploy a Rattle
application in one SDK host and OpenZeppelin’s original Rust Wasm in another.
They check the exact verified bytes before accepting the run. Each test
sends identical XDR inputs directly to the two applications. The RWA
uses independent [Rust](host/guest/policy/src/lib.rs) and
[Rattle](../../examples/rwa/policy.rt) versions of the policy.

| Reference | Public methods | Examples of matching behavior |
| --- | ---: | --- |
| [Fungible vault](host/tests/openzeppelin/ports/vault.rs) | 25 | Share rounding after donations, capacity, zero amounts, allowance expiry, delegated withdrawals and settlement against a Stellar Asset Contract. |
| [Enumerable NFT](host/tests/openzeppelin/ports/collection.rs) | 17 | Ownership indexes, self-transfers, approval lifetime, revocation events and delegated burns. |
| [RWA token](host/tests/openzeppelin/ports/asset.rs) | 47 | Manager authority, role indexes, freezes, recovery, token allowances, repeated recipients, failed batches and administrator handoff. |

Each scenario checks return values or exact errors, recorded authorizations,
events including rolled-back events, and the ledger state of companion
contracts. Both applications must roll back on failure. Each of the 89
public methods must be exercised. Two queries on a fresh RWA token,
`onchain_id` and `version`, return the expected errors 308 and 309.

The [history tests](host/tests/openzeppelin/ports/history.rs) run 16
repeatable sequences of 48 calls per application. Both implementations
receive the same inputs even after an error. Each sequence must include
successes and rejections. Every 16 steps the tests also check that RWA
balances sum to the supply, locked amounts fit the balance, NFT ownership
indexes agree and vault accounting matches share balances and the
underlying asset contract. A failure reports the seed and step.

The unsigned tests first run each call with authorization on a copy of
the ledger. They require a successful result and a matching, nonempty
authorization tree. The same arguments must fail with no signatures and
leave all live state intact. Separate cases test a deadline while a
temporary entry still exists and after the entry has been evicted.

The [constructor tests](host/tests/support/creation.rs) send the same
`CreateContractV2` operation to each host with invalid inputs. They check
that no part of the failed creation reached the ledger, then retry with
one correction at the same address and compare the resulting authorization
and events. Soroban maps recoverable constructor failures to
`Context/InvalidAction`. The tests compare that host error and do not
infer the original contract error from it.

The lifetime tests read corresponding persistent keys on each host after
balance, freeze, role and NFT queries. For vault shares the test checks
one ledger before renewal and at the threshold. The [proof tests](typed/lifetimes.rs)
change the key, storage class or extension arguments and attempt writes
and removals under a lifetime-only permission.

The examples retain their own storage layouts to support existing instances.
The comparison observes application state through public methods. The
[paired Wasm tests](parity/) also compare the complete ledger against
our independent Rust versions, including keys and lifetimes. These
tests describe the covered cases. Resource consumption, private storage and
behavior for arbitrary inputs can still differ from OpenZeppelin.

### Client interoperability

Run `make test-openzeppelin-clients` with the same environment to check
the entire reference interface. Here the generated client forwards a
call to the original contract. Use this check when changing bindings or
the calling convention. A successful client call gives no evidence that
Rattle implements the called contract’s internal logic.

| Check | Reference surface | Evidence required |
| --- | --- | --- |
| [Interface declarations](interfaces.rs) | 1,005 callable signatures, 50 constructors and 3 account callbacks | Regenerate the interface in Rattle, encode it as Stellar XDR and compare parameter names, types and return types. |
| [Data and events](interfaces.rs) | 272 user type layouts and 433 event schemas | Preserve field order, types, enum discriminants, static topics, indexed fields and payload format. Counts include declarations repeated across different modules. |
| [Event publication](host/tests/openzeppelin/dispatch/bindings.rs) | All 433 event schemas | Emit each event from Rattle in the SDK host. Compare the contract ID, topic sequence and payload with the original specification. |
| [Host entry points](host/tests/openzeppelin/dispatch/bindings.rs) | All 50 constructors and 3 account callbacks | Register each constructor with typed arguments and read them back in order. Exercise each callback with a single-use approval and reject changes to the payload, witness or context. |
| [Verified adapters](host/tests/openzeppelin/surface.rs) | 60 modules | Build each adapter with both provers. Require an actual successful call through the adapter and the original Wasm with matching return values. |
| [Direct and forwarded calls](host/tests/openzeppelin/dispatch.rs) | 1,005 public methods | Run the same typed input twice from identical ledger snapshots. Check the target, method, arguments, return value or error, committed events and resulting ledger state. |

The [test contracts](support/bindings.rs) exercise the parts of the interface a client cannot call. These contracts contain their own Rattle code. For the account checks the SDK preloads one approved request. A second use fails. This tests how Soroban passes typed values to the callback. Each reference account has its own authentication policy.

The runner reports successful returns and matching rejections separately. For example, a typed transfer can reach the right contract and fail because the sender has no balance. A rejection counts toward the call comparison only if the host trace confirms that the target received the exact arguments and rejected the direct call the same way. A rejection never satisfies the successful-call requirement for a module.

[Additional comparisons](host/tests/openzeppelin/mod.rs) exercise supply
caps, vault donations and NFT indexes using cross-contract calls. For
complete application comparisons, run `make test-openzeppelin`.

To check installed code separately, run `make verify-deployed` from a
deployed example’s directory. It compares the fetched Wasm with your
local output before replay.
