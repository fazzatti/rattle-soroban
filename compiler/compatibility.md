# Soroban compatibility

The compiler accepts a subset of [Rattle](https://github.com/anthropics/rattle)
with [Soroban extensions](soroban.md) modeled on the Rust SDK. It emits
protocol 30 Wasm directly. Start with [migration](README.md#migrate-rust-source)
to make a verified port. To build a trusted project unchanged, use the
[explicit Cargo path](README.md#build-an-existing-rust-sdk-project). It uses
the actual Rust compiler, dependencies, build scripts and procedural macros
on Stellar’s guest target, then checks protocol 30 metadata and the SDK
interface. It requires `--unverified`. The direct `.rt` compiler accepts
the forms described below. General Rust can require a manual port.

## SDK and protocol parity

The reference is the public contract API of Soroban SDK 30.1.0 on
`wasm32v1-none`, including `alloc`, `hazmat-address` and `hazmat-crypto`,
plus the production host functions of protocol 30. Match the published
interface as well as return values, errors, authorization, events and
ledger changes for the same call. Count each inventory separately.
SDK methods, generated clients, trait methods and operations can overlap.

[Metadata tests](tests/sdk_syntax/abi.rs) decode the published SDK
declarations, including documentation and arbitrary metadata. Typed
Rattle builds record [`rattlever` and `sdkcompat`](soroban.md#names-metadata-and-the-contract-interface).
The compatibility version follows the pinned SDK. The compact numeric
backend omits those labels. Only the explicit Cargo path runs the Rust
toolchain and Stellar CLI to produce the guest.

The SDK's `ToXdr` and `FromXdr` conversions are included. Native test
utilities, generated schema internals and the two host test functions
are outside the contract API. The [protocol checks](tests/protocol.rs)
use the upstream function list and XDR variants to check all production
signatures, all 26 specification types and all six entry kinds. They also
check that the compiler rejects both test functions.

## Formal verification scope

SDK API availability, host behavior and proof coverage answer different
questions. Version 0.4.0 adds [typed contract laws](verification.md), a
[pinned SEP-41 checklist](verification.md#the-token-profile) and a
[three-contract proof](verification.md#link-the-regulated-vault). Read the
host assumptions and the actual contract's statements before reusing a
result. A Rust SDK build, a mechanically migrated contract and an annotated
Rattle port have separate evidence. Proofs do not transfer between them.

## Check a language feature

| Question | Where to start |
| --- | --- |
| Which contract types and entry points are supported? | [Language guide](soroban.md#types-and-values) and [SDK fixtures](tests/parity/) |
| What can be verified about an invocation? | [Rules and effects](soroban.md#specifications) |
| How does the compiler handle an existing SDK project? | [Migration](README.md#migrate-rust-source) and [explicit SDK builds](README.md#build-an-existing-rust-sdk-project) |
| Where are integer semantics checked? | [Integer tests](tests/integer_methods/) and [instruction-level proofs](tests/compiler_proofs/) |
| How are ledger effects checked? | [SDK host](tests/#stellar-sdk-host) and [protocol operations](tests/host/tests/protocol.rs) |

[Workshop credits](../examples/credits/) implements the SDK's
`TokenInterface` and uses the ordinary `TokenClient`. [An asset adapter](tests/parity/asset/contract.rt)
implements all 17 `StellarAssetInterface` methods against a local Stellar
Asset Contract. Both use the SDK's signatures, including the muxed transfer
destination. [Conversion and event examples](tests/parity/extensions/contract.rt)
cover recoverable conversion errors, XDR failures, event inspection, argument
tuples and PRNG traits. The [typed call examples](soroban.md#nested-call-results)
preserve the distinction between an aliased result and a literal return type.
[Directory lookups](tests/host/tests/values/inferred_get/guest.rt)
infer required and optional values without a preceding write. The
[storage defaults](soroban.md#storage-keys) distinguish a missing entry,
a stored empty value and a failed decode.
[Inventory bins](tests/host/tests/values/inferred/guest.rt) infer SDK
vector and map types from the first edit. [Borrowed identifiers](tests/host/tests/values/heap_slice/guest.rt)
copy a Rust buffer into an SDK vector and check that later edits to the
buffer leave the earlier vector unchanged.
[Tuple arguments](tests/host/tests/values/tuple_args/guest.rt) convert
byte arrays and borrowed slices after evaluating the full argument tuple.
[Optional inputs](tests/host/tests/values/optional_inputs/guest.rt)
keep an absent value distinct from present empty text or bytes when
converting to a `Val` or XDR. [Journal rows](tests/host/tests/values/wire/byte_words.rt)
exercise fixed byte arrays in local tuple keys and values, including a
wrong-length inner item.
[Storage examples](tests/parity/presence/contract.rt) check the difference
between a local `Some(Void)` and a record decoded after serialization.
[Collection checks](tests/host/tests/values/wire.rs) compare XDR from
the same SDK source compiled natively and as direct Wasm. The inputs
include a byte object and a contract error. Each inferred vector,
map and nested tuple must lose its private presence tag at serialization.
The [direct call and callback examples](tests/host/tests/values/wire/returns.rt)
keep variants in tuples, private returns and function items. An SDK
lookup or a generated client decodes the wire representation first.
The [nested return cases](soroban.md#handling-missing-values-and-errors)
check early exits and the rollback of a write on a host error, including
a code outside the declared enum.

A default SDK event map omits void fields.
Use [`sparse = false`](soroban.md#events-and-batches) for an existing
consumer that requires those keys. Stored contract records keep dense encoding.

The [static ABI example](soroban.md#static-ethereum-abi-packets) decodes
a quote with `sol!`, updates two full-width amounts and returns a preview
without writing any state. [Ordinary methods](soroban.md#local-methods-and-constructors)
can update fields even before an early return. [Local macros](soroban.md#local-declarative-macros)
expand before the compiler checks effects. [Scratch buffers](soroban.md#scratch-buffers-and-slice-positions)
support initialized views and relative positions. [UTF-8 chunks](soroban.md#byte-escapes-and-utf-8-chunks)
preserve malformed bytes without exposing raw memory.

The [shipping example](../examples/shipping/) demonstrates per-item
rounding, `try_fold`, contract errors, owner authorization and a successful
persistent write. The [iterator guide](soroban.md#iterators-and-early-exits)
covers early exit, malformed items and callback evaluation order.
Pointer-sized locals use Wasm's 32-bit width. Keep [named iterators](soroban.md#iterators-and-early-exits)
inside their block and traverse them forwards. Reverse consumers can
operate directly on suitable sources.

The compiler can also [verify a vector loop](soroban.md#verifying-a-vector-loop)
when the method checks authorization or preconditions once and finishes
by processing each item. The RWA example exercises this path for all
seven batch methods. Other dynamic loops may need an explicit upper bound.

## Can I compile Stellar’s counter?

The [overview counter](https://developers.stellar.org/docs/learn/fundamentals/contract-development/overview#spec-shaking)
builds with `--unverified` as written, including `contractmeta!`, the
`Count` alias and the error enum named `Error`. For a default build, add
[verification rules](soroban.md#specifications) for the key, result, event,
step limit and overflow. The [journal example](tests/parity/journal/) shows
a complete annotated example using the same language features.
The [interface command](soroban.md#implement-an-existing-interface) preserves
the error name. The [verified counter](../examples/verified-counter/) has
a separate interface for public and authorized increments.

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
| [Contract Rust dialect](https://developers.stellar.org/docs/learn/fundamentals/contract-development/rust-dialect) | Partial | Use [contract structs, implementation blocks and typed functions](soroban.md#functions-and-storage). The compiler supports integer arithmetic and host collections, including [saved range bounds](tests/parity/buffer/contract.rt) and [partially consumed slices](tests/parity/vectors/contract.rt). As in Soroban, contracts have no floats or threads. [Modules, local contract traits, generic helpers and aliases](soroban.md#modules-traits-and-generic-helpers) use static resolution. [Private helpers](soroban.md#functions-and-storage) can update borrowed locals. [Named closures](tests/parity/directory/contract.rt) retain their captures within the enclosing method. The compiler lacks a general borrow checker, arbitrary trait dispatch and unrestricted procedural macros. |
| [Environment concepts](https://developers.stellar.org/docs/learn/fundamentals/contract-development/environment-concepts) | Partial | [SDK handles](soroban.md#sdk-services-and-value-wrappers) include storage, ledger, address, deployment, PRNG and typed crypto operations. [Private helpers](soroban.md#call-a-private-helper) accept shared service and client borrows. A digest from a trusted operation can be passed to verification. Tests exercise the host implementations. Proofs assume their semantics. |

## [Contract interactions](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions)

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Overview](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/overview) | Partial | Standard [generated clients](tests/parity/clients/contract.rt) expose nested `try_` results. A conversion failure after a successful call preserves the callee's writes. Contract errors and aborts roll them back. A budget failure can still abort the outer transaction. |
| [Cross-contract calls](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/cross-contract) | Partial | [Typed and dynamic calls](soroban.md#contract-clients), nested authorization and rollback run in the host. A proof can require the target, method, arguments and order. It assumes the returned value and cannot rule out re-entry or depth failures across an arbitrary call graph. |
| [Tests](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/tests) | External | The [SDK harness](tests/host/tests/native/) registers native contracts and compiled Wasm, invokes them through the same client and inspects state with `as_contract`. Use Rust `testutils` in the test workspace. A [guest `Env::default()`](tests/parity/state/contract.rt) shares the running invocation. Use the Rust harness to create an isolated test environment. |
| [Stellar transaction](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/stellar-transaction) | External | The [examples](../examples/) use Stellar CLI for deployment, transaction assembly, signing and invocation. The compiler produces the contract and its interface. It does not manage keys, transaction XDR, fees or submission. |
| [Transaction simulation](https://developers.stellar.org/docs/learn/fundamentals/contract-development/contract-interactions/transaction-simulation) | External | Use Stellar CLI or RPC to check the transaction footprint and required authorizations. A local contract proof cannot establish whether the network will accept a transaction. |

## [Types](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types)

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Built-in types](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/built-in-types) | Supported | All listed contract value types have [source declarations](tests/fixtures/builtins.rt) and [host tests](tests/host/tests/values.rs), including 256-bit numbers, time, bytes, muxed addresses and options. The [type guide](soroban.md#types-and-values) describes limits on combinations such as nested options. Method coverage varies. |
| [Integer arithmetic](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/integer-arithmetic) | Partial | [Signed remainders, casts and shifts](#integer-porting-checks) follow Rust's checked release profile. [Primitive methods](soroban.md#integer-behavior) include checked, wrapping, saturating and overflowing variants. The [vault](../examples/vault/vault.rt) uses wide intermediates. Only the documented operations and widths are available. |
| [Custom types](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/custom-types) | Supported | Named and tuple structs, unit and payload variants, integer enums and error enums have [XDR encodings](src/soroban/abi.rs). All four declarations from this article verified in separate contracts that return the input unchanged. The [parser](src/soroban/parse.rs) checks name limits. Use concrete types. Rust crate paths, reserved names and arbitrary derives have restrictions. |
| [Fully-typed contracts](https://developers.stellar.org/docs/learn/fundamentals/contract-development/types/fully-typed-contracts) | Partial | The [protocol suite](tests/protocol.rs) round-trips all 26 specification type tags and six entry kinds. The compiler reads and generates Rattle interfaces and clients. Use Stellar tooling to generate application bindings, including JavaScript or TypeScript. |

### Borrowed arguments and event data

A [shared SDK argument](soroban.md#borrow-an-sdk-argument) such as
`&Address` has the same contract specification as an `Address`. A local
event may retain that reference with a named lifetime. The
[sale and order examples](tests/parity/eventmaps/contract.rt) check missing
authorization, five topics, the full 13-topic SDK tuple and a unit event
with void data. Public `&mut` inputs and borrowed results are rejected.
See [the declaration limits](soroban.md#borrowed-fields-and-topic-limits).

A private helper can take a shared Rust slice. For example,
[`snapshot`](tests/host/tests/values/wire/storage_order.rt) accepts
`&[u8]` from a fixed array or a subrange. The helper sees the length
of that range. Its argument and the helper itself stay out of the
contract specification. Use `Bytes` on the public boundary.

### Declaring an interface

[Lint levels](soroban.md#modules-traits-and-generic-helpers) on SDK traits
and implementations do not affect the generated interface. The
[client and spec cases](tests/sdk_syntax/traits.rs) compare Wasm with
and without the attributes. Editing the exported documentation changes
the spec bytes.

Use [an SDK alias](soroban.md#use-a-local-name-for-the-sdk) in `crate_path`
on a contract, implementation, type, error or event. Check the
[journal example](tests/parity/journal/contract.rt) for the returned
record, event, stored total and rejection code after a failed credit.
A [trait with custom helper names](soroban.md#build-a-trait-interface-without-calling-a-contract)
can build argument tuples and inspect declarations without a remote call.
The [batch dispatcher](soroban.md#match-a-batch-of-requests-to-offers)
uses a generated client and verifies which pairs it attempts, including
what happens to the offer on each outcome. It trusts the callee's reply.

### Importing an SDK interface

Use the [imported trait](soroban.md#implement-the-imported-trait) to
implement an existing API or the generated client to call it. An imported
implementation takes `Env` first. The environment does not count toward
the exported arity. For SDK 30 qualified names, the
[comparison with the pinned SDK](tests/host/tests/qualified_names.rs)
checks the reduced XDR, including enum case order, event names and
references inside collections. Review [renamed types](soroban.md#resolve-imported-names)
before porting callers. A matching signature alone cannot establish
equivalent authorization or storage behavior.

### Integer porting checks

Use the [arithmetic example](tests/parity/arithmetic/contract.rt) to check
how signed remainders and shifts behave at the limits of a type.

| Expression | Expected result | Why it matters |
| --- | --- | --- |
| `-7_i64 % 3` | `-1` | Primitive remainder keeps the dividend’s sign. |
| `(-7_i64).rem_euclid(3)` | `2` | Use Euclidean remainder for a nonnegative result. |
| `(1_u64 << 32) as u32` | `0` | A narrowing cast drops high bits. |
| `2_u32.checked_shl(31)` | `Some(0)` | The count fits even though the shifted bit falls off. |
| `i64::MIN % -1` | Trap | `checked_rem` returns `None` for the same operands. |

[Signed token amounts](tests/parity/amounts/contract.rt), [power limits](tests/parity/limits/contract.rt)
and [seeded sequences](tests/parity/random/contract.rt) cover wider values
and overflow. The three results of `scale(i128::MAX, 2)` are `None`, `-2`
and `i128::MAX`, in that order. Checked failure affects one field. The
[Wasm checks](tests/compiler_proofs/wide/tuple.rs) follow two checked
results even when the first one fails. Test the rounding rule of each
financial calculation separately.

Primitive [integer constants](soroban.md#integer-constants) can also
express wrapping, clamping, rotation, bit counts, byte swaps, absolute
distance and midpoint. The destination type of `abs_diff` is unsigned.
A shift by the full width fails in ordinary constant arithmetic, while
a rotation by that count leaves the input unchanged.

### SDK extensions on private types

The public method inventory counts SDK declarations. The Rattle fixtures
exercise [concrete implementations](soroban.md#implement-an-sdk-trait-on-a-private-type)
of the SDK's codec, event, marker and unwrap traits, plus [custom draws
and shuffles](tests/host/tests/values/wire/prng_local.rt). The
[host checks](tests/host/tests/values/wire/extensions.rs) compare the
child's stored values, event contents, codec errors, shuffle results and
the next draw. The [request example](soroban.md#inspect-a-generated-request-before-sending-it)
checks a generated argument field and a conversion's associated error.
A [generic record and enum](tests/host/tests/values/wire/generic_codecs.rt)
use their own conversions inside collections and during ledger and XDR
round trips. [Associated type tests](tests/typed/conversions/user/generic_codecs.rs)
include an implementation whose error depends on the payload type.
A [ticket roster](../examples/roster/) uses a private `Borrow<u32>` search
key with a validation step, a const-generic byte width and an SDK digest.
The [conversion bounds](soroban.md#choose-the-conversion-type-in-a-generic-helper)
can select a concrete input or output other than `Val`. When that pair
is known, a helper can infer the error in `Error = E`. The
[deployment tests](tests/host/tests/values/wire/deployment_inputs.rt)
distinguish generic salt and upload arguments from the concrete field of
`ContractExecutable::Wasm`.

Each test has a specific source program and set of types. Unsupported
generic Rust implementations may still require the Cargo path.

### Reading converted values

In the [stock-room example](../examples/quantity/), a private `Quantity`
can reject an out-of-range stored
value while keeping a plain `u32` in the ledger. The [private conversion
guide](soroban.md#define-a-private-sdk-conversion) covers direct and blanket
trait methods. A missing element, a stored empty value and a failed
conversion have different results. [Host assertions](tests/host/tests/values/wire/quantity.rs)
check all three through nested vectors, maps, tuples and results.

The [conversion examples](tests/parity/extensions/contract.rt) include
`Result` inside a tuple, undeclared contract error codes and a fixed-size
byte reply to a cross-contract call. The [XDR examples](tests/parity/xdrparts/contract.rt)
serialize a string and its bytes with different tags. A wrong width can
be handled locally after `from_xdr`. Malformed XDR traps at the host.
For a contract signature, replace a 13-field tuple with a named record.

## [Storage](https://developers.stellar.org/docs/learn/fundamentals/contract-development/storage)

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Persisting data](https://developers.stellar.org/docs/learn/fundamentals/contract-development/storage/persisting-data) | Partial | Use [instance, persistent or temporary storage](soroban.md#storage-keys) with typed reads, writes, updates, deletion and dynamic keys. The [records pair](tests/parity/records/contract.rt) checks enum, tuple, vector, record, map and mixed `Val` keys. [Mixed values](soroban.md#read-a-stored-value-as-a-different-type) use a checked projection on each read. Reading an incompatible stored tag traps. Keep existing encodings on upgrades. |
| [State archival](https://developers.stellar.org/docs/learn/fundamentals/contract-development/storage/state-archival) | Partial | [Lifetime operations](tests/parity/leases/contract.rt) cover entry and code TTL, including extension limits. Restoration requires network tooling. |

## Authorization

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Authorization](https://developers.stellar.org/docs/learn/fundamentals/contract-development/authorization) | Partial | `require_auth`, `require_auth_for_args`, [delegation](tests/host/tests/delegation/) and [contract accounts](tests/host/tests/wallet/) have host coverage. Review each caller's authorization requirements before deployment. |

## [Errors and debugging](https://developers.stellar.org/docs/learn/fundamentals/contract-development/errors-and-debugging)

The [direct backend](soroban.md#resource-objectives) can propagate a
declared contract error through private functions using the SDK error
word. On protocol 30 the caller observes the original contract error
and failed writes roll back. A raw Wasm harness can see a returned
error word. In the memory plan a missing required field can produce
an object lookup diagnostic. SDK callers still see a failed conversion
and the public recovery behavior is checked by the
[malformed storage tests](tests/host/tests/sep41/metadata.rs).

A typed SDK call such as `items.last_unchecked()` can reuse an imported
indexed getter. An empty vector or byte string still fails with
`Object/IndexBounds`. The diagnostic may identify the indexed operation.
Explicit host calls such as `host::vec_back(items)` retain the named
import. The SDK's `Vec::get_unchecked` and `Bytes::get_unchecked` still
use host indexing when the collection comes from a private array.
This preserves the host error for a bad index. A direct Rust array
lookup can instead check the bounds in Wasm. See the
[endpoint tests](tests/internal/endpoints.rs) and
[host failure checks](tests/typed/conversions/linear.rs).

When calling the host directly, a tuple argument or result uses a
Soroban vector handle. For example, `host::vec_len((1u32, 2u32))`
returns `2` regardless of which objects already exist. The compiler
keeps the host adapter for direct vector and byte operations, even
when the same method also works with a local array. The
[tuple and byte tests](tests/typed/conversions/tuple_regression.rs)
exercise both optimization goals and malformed inputs.

| Stellar article | Coverage | What works and where the boundary is |
| --- | --- | --- |
| [Generate contract errors](https://developers.stellar.org/docs/learn/fundamentals/contract-development/errors-and-debugging/errors) | Partial | Use `#[contracterror]`, `Result`, `?`, [dynamic and literal error guards](soroban.md#handling-missing-values-and-errors), `assert_with_error!` and `panic_with_error!` for [typed errors and rollback](tests/parity/clients/). Ordinary assertions and `panic!` abort without a contract error code. Keep published error codes stable. |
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
3. Add [host tests](tests/#stellar-sdk-host) for successful calls, boundary
   values, rejected calls and upgrades from existing state.
4. Verify the deployed bytes before relying on a proof.

Use [compiler coverage](tests/README.md#compiler-coverage) to find untested
implementation code. It cannot establish compatibility with a Rust contract.
