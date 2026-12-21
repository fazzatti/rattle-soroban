# Soroban compatibility

The compiler accepts a subset of [Rattle](https://github.com/anthropics/rattle)
with [Soroban extensions](soroban.md) modeled on the Rust SDK. It emits
protocol 30 Wasm directly. Start with [migration](README.md#migrate-rust-source)
to check an existing Rust project. Cargo dependencies, procedural macros
and arbitrary Rust code can require a manual port.

## What the tests measure

| Question | Evidence | Scope |
| --- | --- | --- |
| Which SDK methods have a working example? | [523 of 572 methods (91.4%)](tests/parity/#sdk-method-inventory) | The denominator comes from SDK 30.1.0's Wasm documentation. It includes generated token clients and argument builders. The remaining methods expose low-level `Val` operations and specification bytes. |
| Does a port behave like the Rust implementation? | [Paired Rust and Rattle guests](tests/parity/) | The suite compares the ABI, direct calls and transaction simulation, including errors, nested input changes, ledger access, authorization, events, rollback and resource use. |
| Can I migrate an existing SDK example? | [14 pinned Stellar examples](tests/parity/#compare-stellars-own-examples) | The original Rust and each mechanically migrated guest agree on the tested paths. These ports still need specifications for a verified build. |
| Can a module call the Soroban host? | [200 of 200 protocol imports](tests/host/tests/protocol.rs) | Tested in the local host. Raw calls can need `--unverified`. |
| How closely do the RWA, vault and collectible match OpenZeppelin? | [89 public methods across three applications](tests/README.md#contracts-implemented-in-rattle) | Each Rattle implementation runs directly against the original Wasm on a separate host. Tests compare results, errors, authorizations, events and the effects on other contracts. |
| Can I call other OpenZeppelin contracts? | [60 reference modules](tests/README.md#client-interoperability) | Verified clients call the original Wasm. This measures interoperability. |
| Which properties are proved? | [Proof boundaries](soroban.md#proof-boundaries) | The answer depends on the declared rules, supported model and assumptions about the host and callees. |

The SDK count requires a call in both sources, the resolved Rust receiver
and a successful paired invocation of the entry point. The percentage
applies to that method inventory. It cannot tell you whether an arbitrary
Rust contract will port, which paths the tests reached inside each method
or how much of the Stellar guide applies to a specific contract.

The compiler can also [verify a vector loop](soroban.md#verifying-a-vector-loop)
when the method checks authorization or preconditions once and finishes
by processing each item. The RWA example exercises this path for all
seven batch methods. Other dynamic loops may need an explicit upper bound.

## Can I compile Stellar’s counter?

The [overview counter](https://developers.stellar.org/docs/learn/fundamentals/contract-development/overview#spec-shaking)
builds with `--unverified` as written, including `contractmeta!`, the
`Count` alias and the error enum named `Error`. For a default build, add
[verification rules](soroban.md#specifications) for the key, result, event,
step limit and overflow. The [journal pair](tests/parity/journal/) shows
a complete annotated example using the same language features.

The Rust and Rattle builds exposed the same four interface entries.
Unused `Draft` and `Reset` declarations were omitted. Both guests returned
the same snapshot, emitted the same event, rejected a step of 101 with
code 1 and preserved the count on overflow. The [interface command](soroban.md#implement-an-existing-interface)
preserves the error name. The repository’s [verified counter](../examples/verified-counter/)
has a separate interface for public and authorized increments.

## Reading the guide

The tables follow 19 articles in Stellar’s [Smart Contracts guide](https://developers.stellar.org/docs/learn/fundamentals/contract-development)
at this [documentation revision](https://github.com/stellar/stellar-docs/tree/9d870498e1f696c74cd3eb1e64629048b0dfe929/docs/learn/fundamentals/contract-development).
Last checked on 2026-12-20 against [SDK 30.1.0](tests/host/Cargo.toml).

- **Supported** covers the forms in the article.
- **Partial** flags a source, host, tooling or proof limitation relevant to a port.
- **External** identifies work done by the SDK test host, CLI or RPC.

## Contract model

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Overview](https://developers.stellar.org/docs/learn/fundamentals/contract-development/overview) | Partial | The [Wasm module](src/soroban/backend/mod.rs) includes the environment and public contract specification. Literal `contractmeta!` entries and [reachable types and events](src/soroban/abi.rs) follow the SDK conventions. Code selection runs on the compiler's supported declarations. Check the interface when upgrading. |
| [Contract Rust dialect](https://developers.stellar.org/docs/learn/fundamentals/contract-development/rust-dialect) | Partial | Use [contract structs, implementation blocks and typed functions](soroban.md#functions-and-storage). The compiler supports integer arithmetic and host collections. As in Soroban, contracts have no floats or threads. The compiler lacks a general Rust borrow checker, user-defined generics and arbitrary traits or procedural macros. |
| [Environment concepts](https://developers.stellar.org/docs/learn/fundamentals/contract-development/environment-concepts) | Partial | [SDK handles](soroban.md#sdk-services-and-value-wrappers) include storage, ledger, address, deployment, PRNG and typed crypto operations. A digest from a trusted operation can be passed to verification. Tests exercise the host implementations. Proofs assume their semantics. |

## [Contract interactions](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions)

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Overview](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/overview) | Partial | Standard [generated clients](tests/parity/clients/contract.rt) expose nested `try_` results. A conversion failure after a successful call preserves the callee's writes. Contract errors and aborts roll them back. A budget failure can still abort the outer transaction. |
| [Cross-contract calls](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/cross-contract) | Partial | [Typed and dynamic calls](soroban.md#contract-clients), nested authorization and rollback run in the host. A proof can require the target, method, arguments and order. It assumes the returned value and cannot rule out re-entry or depth failures across an arbitrary call graph. |
| [Tests](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/tests) | External | The [SDK harness](tests/host/tests/native/) registers native contracts and compiled Wasm, invokes them through the same client and inspects state with `as_contract`. Use Rust `testutils` in the test workspace. There is no `.rt` test runner or in-contract `Env::default()`. |
| [Stellar transaction](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/stellar-transaction) | External | The [examples](../examples/) use Stellar CLI for deployment, transaction assembly, signing and invocation. The compiler produces the contract and its interface. It does not manage keys, transaction XDR, fees or submission. |
| [Transaction simulation](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/transaction-simulation) | External | Stellar CLI and RPC simulate transactions to collect the footprint, resources and required authorizations. A successful local proof does not predict the budget or replace recording and enforcing simulation. |

## [Types](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types)

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Built-in types](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/built-in-types) | Supported | All listed contract value types have [source declarations](tests/fixtures/builtins.rt) and [host tests](tests/host/tests/values.rs), including 256-bit numbers, time, bytes, muxed addresses and options. The [type guide](soroban.md#types-and-values) describes limits on combinations such as nested options. Method coverage varies. |
| [Integer arithmetic](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/integer-arithmetic) | Partial | [Signed remainders, casts and shifts](#integer-porting-checks) follow Rust's checked release profile. [Primitive methods](soroban.md#integer-behavior) include checked, wrapping, saturating and overflowing variants. The [vault](../examples/vault/vault.rt) uses wide intermediates. Only the documented operations and widths are available. |
| [Custom types](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/custom-types) | Supported | Named and tuple structs, unit and payload variants, integer enums and error enums have [XDR encodings](src/soroban/abi.rs). All four declarations from this article verified in separate contracts that return the input unchanged. The [parser](src/soroban/parse.rs) checks name limits. Use concrete types. Rust crate paths, reserved names and arbitrary derives have restrictions. |
| [Fully-typed contracts](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/fully-typed-contracts) | Partial | The [protocol suite](tests/protocol.rs) round-trips all 26 specification type tags and six entry kinds. The compiler reads and generates Rattle interfaces and clients. Use Stellar tooling to generate application bindings, including JavaScript or TypeScript. |

### Integer porting checks

The [arithmetic pair](tests/parity/arithmetic/) and its
[boundary tests](tests/parity/tests/arithmetic.rs) check these expressions
in independently compiled Wasm. They are useful regression cases for a port.

| Expression | Result in both guests | Why it matters |
| --- | --- | --- |
| `-7_i64 % 3` | `-1` | Primitive remainder keeps the dividend’s sign. |
| `(-7_i64).rem_euclid(3)` | `2` | Use Euclidean remainder for a nonnegative result. |
| `(1_u64 << 32) as u32` | `0` | A narrowing cast drops high bits. |
| `2_u32.checked_shl(31)` | `Some(0)` | The count fits even though the shifted bit falls off. |
| `i64::MIN % -1` | Trap | `checked_rem` returns `None` for the same operands. |

[Signed token amounts](tests/parity/tests/amounts.rs), [power limits](tests/parity/tests/limits.rs)
and [seeded sequences](tests/parity/tests/sequences.rs) cover wider values
and overflow. Test the rounding rule of each financial calculation separately.

## [Storage](https://developers.stellar.org/docs/learn/fundamentals/contract-development/storage)

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Persisting data](https://developers.stellar.org/docs/learn/fundamentals/contract-development/storage/persisting-data) | Partial | Use [instance, persistent or temporary storage](soroban.md#storage-keys) with typed reads, writes, updates, deletion and dynamic keys. A dynamic `Val` key needs a separate domain from other key families. Exact key encodings matter for upgrades. |
| [State archival](https://developers.stellar.org/docs/learn/fundamentals/contract-development/storage/state-archival) | Partial | [Lifetime operations](tests/parity/leases/) cover entry and code TTL, including extension limits. Expired temporary state disappears. Restoring archived contract data requires simulation and transaction processing. A local proof cannot promise restoration. |

## Authorization

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Authorization](https://developers.stellar.org/docs/learn/fundamentals/contract-development/authorization) | Partial | `require_auth`, `require_auth_for_args`, [nested authorization and delegation](tests/host/tests/delegation/), and [contract accounts](tests/host/tests/wallet/) have compiler and host coverage. A proof checks the specified calls and arguments. Signature validity, invocation-tree matching, replay protection and wallet behavior depend on the host, account and transaction. |

## [Errors and debugging](https://developers.stellar.org/docs/learn/fundamentals/contract-development/errors-and-debugging)

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Generate contract errors](https://developers.stellar.org/docs/learn/fundamentals/contract-development/errors-and-debugging/errors) | Partial | Use `#[contracterror]`, `Result`, `?`, `assert_with_error!` and `panic_with_error!` for [typed errors and rollback](tests/parity/clients/). Ordinary assertions and `panic!` abort without a contract error code. Keep published error codes stable. |
| [Debugging modes](https://developers.stellar.org/docs/learn/fundamentals/contract-development/errors-and-debugging/debugging) | Partial | [Release diagnostics](soroban.md#diagnostics-in-a-release-build) follow the SDK rules for `log!`, `debug_assert!` and related calls. Use [proof output](README.md#read-verification-output), `--verbose` and local SDK tests for diagnosis. The compiler does not provide a guest source debugger. |
| [Debugging contract errors](https://developers.stellar.org/docs/learn/fundamentals/contract-development/errors-and-debugging/debugging-errors) | External | The compiler identifies local parse and proof failures. The SDK test host, Stellar CLI and RPC expose invocation diagnostics, simulation errors and transaction status. Network failure analysis requires the transaction and ledger context. |

## Lifecycle

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Contract lifecycle](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-lifecycle) | Partial | Constructors, [deployment and upgrades](tests/host/tests/lifecycle/), [shared executable references](tests/host/tests/sdk/releases.rs) and [state migration](tests/fixtures/migration.rt) have local tests. Uploading, creating an instance, monitoring, restoring and operating it on a network need external tooling. Upgrade authority belongs to the contract. |

## Check a port

1. Review [migration output](README.md#migrate-rust-source) and add rules
   for authorization, storage changes, results, events and expected failures.
2. Compare generated [interfaces](soroban.md#implement-an-existing-interface).
   Include metadata, field names, storage key shapes and numeric error codes.
3. Add [paired tests](tests/parity/#add-a-pair) for successful calls,
   boundary values, rejected calls and upgrades from existing state.
4. Check resource budgets and simulate the actual transactions on your
   intended network. Verify the deployed bytes before relying on a proof.

Use [compiler coverage](tests/README.md#compiler-coverage) to find untested
implementation code. It cannot establish compatibility with a Rust contract.
