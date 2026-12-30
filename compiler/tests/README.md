# Testing the compiler

Run these commands from the repository root after [setting up the compiler](../README.md#build-the-compiler). Local suites need no signing keys or RPC server. Deployment is a separate, explicit step in the [Testnet guides](../../examples/).

For feature coverage, use the [Stellar compatibility guide](../compatibility.md).
These measurements describe the code, interfaces and execution paths tested.

| Goal | Command | What a pass establishes |
| --- | --- | --- |
| Check the compiler | `make test` | CLI, diagnostics, proof acceptance and rejection, Wasm execution and replay tests pass. |
| Prove compiler kernels | `make prove-core` | [Bit-vector proofs](compiler_proofs/) compare decoded instructions with reference semantics. The suite includes [checked range sums](compiler_proofs/range_sum.rs), [dynamic symbol encoding](compiler_proofs/symbols.rs), symbol ordering, private reference updates and [linear memory](compiler_proofs/linear.rs). SDK checks cover [error words](compiler_proofs/error.rs), [TTL](compiler_proofs/ttl.rs), [event data](compiler_proofs/protocol/eventmaps.rs), [nested authorization](compiler_proofs/protocol/nested.rs) and [contract deployment](compiler_proofs/protocol/factory.rs). Mutated instructions and field names must yield counterexamples. |
| Compare SDK conversions | `SDK_TOOLCHAIN=1.96.0 make test-conversions` | The [conversion inventory](parity/#sdk-conversion-inventory) builds direct and optimized Rust guests for 317 conversions, 133 other operations and 35 formatters. It compares interfaces, return values, failures, state and resource use. |
| Compare Rust integer operations | `SDK_TOOLCHAIN=1.96.0 make test-integers` | [All 1,325 method and type combinations](integer_methods/) in the pinned Rust inventory have successful paired calls. Outcomes, side effects and simulation match on the recorded inputs. |
| Measure compiler coverage | `make coverage` | The gate requires execution of 100% of the measured compiler lines and functions. Region coverage is reported separately. |
| Compare with Rust | `SDK_TOOLCHAIN=1.96.0 make test-parity` | Verified guests and migrated inputs agree with independently compiled Rust Wasm on the [comparison suite](parity/), including [older SDK calls](parity/#older-sdk-contracts), [109 named SDK items](parity/#named-sdk-items), [446 Rust core methods](parity/#rust-core-methods) and [285 allocation library methods](parity/#rust-collections). |
| Recheck the five verification examples | `make verify-examples` | Both emission modes, preservation across builds, all SAT and UNSAT queries and the linked regulated vault. |
| Check Unicode data and code | `SDK_TOOLCHAIN=1.96.0 make test-unicode` | [All valid scalars](unicode/) have matching properties and case expansions in Rust, the constant evaluator and the emitted Wasm. |
| Build a complete Rust SDK workspace | `SDK_TOOLCHAIN=1.96.0 make test-sdk` | The [pace application](../../examples/pace/) uses a path dependency and two feature selections. Both Rust artifacts match Stellar builds. Their migrated versions and the verified guest agree with Rust on all three exports. |
| Build a guest with an imported contract | `SDK_TOOLCHAIN=1.96.0 make test-sdk-workspace` | [Two local libraries and an imported Wasm](parity/#sdk-workspace-with-an-imported-contract) build with identical bytes. The local SDK checks administration, authorization, stored records and token balances. |
| Import Rust dependencies | `SDK_TOOLCHAIN=1.96.0 make test-ark` | [One upstream SDK project](parity/#rust-dependency-example) builds byte for byte, exceeds the default CPU limit on both imported cases and returns the expected booleans at a separately metered higher limit. |
| Port Stellar’s examples | `SDK_TOOLCHAIN=1.96.0 make test-stellar` | [40 original SDK examples](parity/#compare-stellars-own-examples) match the migrated Wasm on calls, errors, state, simulation and resources. The suite requires two proof passes and identical execution bytes for 124 entry points across all 40 ports, including 15 constructors. Nineteen use generated rules and 21 add reviewed properties. |
| Exercise the protocol | `make test-host` | Compiled Wasm runs inside the pinned Stellar SDK host, including three upgrades with existing state. |
| Compare independent applications | `OZ_SOURCE=/path/to/stellar-contracts make test-openzeppelin` | The RWA, vault and collectible match the pinned OpenZeppelin contracts on the [direct comparisons](#contracts-implemented-in-rattle). |
| Check generated clients | `OZ_WASM=/path/to/wasm make test-openzeppelin-clients` | Generated Rattle clients call all 60 original modules and preserve their interfaces. |
| Exercise the CLI plugin | `make test-plugin` | Stellar finds `stellar-rattle` and runs the project, migration and verification commands. |
| Check installation and documentation | `make test-release` | Python 3 checks install links, example commands, [RPC resource totals](parity/resources/rpc/test_summary.py) and [prover recovery](prover_bootstrap.py). Shell tests simulate downloads and reject missing or altered files. |
| Check the standalone package | `make package` | A clean home directory can build, reject, replay and generate a client using the single executable. |

## Batch a change

Finish the implementation and its regressions before starting the suites.
Run `make -k` with the independent targets you need, for example
`make -k test-host test-sdk test-parity test-stellar`. The host runs each
test binary even if another fails. The parity runner collects both the
annotated and migrated host results on the same build. A failed run
leaves the last complete report in place, so use the runner's exit
status before consuming its files. Apply the fixes together.

Run `make coverage` after the corrections. This also runs the compiler
tests, including the independent compiler proofs. Collect all failures
and missing lines together before another coverage run. The gate requires
every compiler line and function. LLVM reports regions separately.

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

## Guest conversions and storage order

Run `RUSTUP_TOOLCHAIN=1.96.0 RATTLE_STORAGE_ORDER=1 make test-host`
to build independent optimized SDK guests for the [stock room](../../examples/quantity/),
[ticket lookup](../../examples/roster/),
[private conversions](host/tests/values/wire/private_inputs.rs),
[generic conversions](host/tests/values/wire/generic_codecs.rs),
[service and event bindings](host/tests/values/wire/owned_handles.rs),
[typed arguments](host/tests/values/wire/argument_markers.rs),
[typed replies from another contract](host/tests/fallible/page_gateway.rs),
[deployment inputs](host/tests/values/wire/deployment_inputs.rs),
[13 constructor arguments](host/tests/values/wire/constructor_thirteen.rs),
[private SDK codecs and events](host/tests/values/wire/extension_methods.rs),
[seeded generators](host/tests/values/wire/prng_local.rs)
and [handle order](host/tests/values/wire/storage_order.rs). The common
runner uses temporary manifests with the host suite's SDK and profile.
The [release host job](../../.github/workflows/release.yml) sets the flag
so a missing or failed Rust build fails that job. Without the flag the
direct guests still run against their expected values. Only the flagged
run compares the optimized Rust builds.

The runner records each successful SDK build. The [interface check](host/tests/sdk_specs.rs)
compiles the same file with Rattle and compares every function name and
arity and every decoded `contractspecv0` entry, including event schemas,
documentation and field order. Sections may appear in a different order.
The runner checks that every recorded build participated. This catches
interface differences even when both invocations return the same value.
The [gateway test](host/tests/fallible.rs) also distinguishes a remote
rollback from an error decoding a successful call. The [constructor
test](host/tests/values/wire/constructor_args.rs) checks the derived
address, all 13 fields and the state after a duplicate salt.

Use the same job to check three interactions between SDK features.

* The [page lookup](host/tests/values/heap_slice.rs) reads a valid byte
  page even when a different page contains a bad tag or length. It checks
  the exact conversion error and compares the stored map as XDR.
* The [warehouse](host/tests/values/wire/owned.rs) compares event fields
  before and after publication. Two distinct Rust values can produce the
  same topic and data bytes. The test checks both local discriminants
  and the event actually recorded by the host.
* The [named client](host/tests/values/wire/private_inputs.rs) sends and
  receives a private digit. A later argument reads the conversion counter.
  Reversing evaluation and encoding changes its observed value. A failed
  encoder aborts before the call, even with the fallible client.

The [conversion checks](host/tests/values/wire/private_values.rs) count
calls in ledger state to distinguish eager arguments from lazy conversion,
the first failed tuple member from a full traversal, and a failed call
from a successful call with an invalid reply. The [typed tests](typed/conversions/user.rs)
exercise diagnostics and public types. The [independent Wasm proof](compiler_proofs/user_values.rs)
checks the blanket method's success, error and trap paths. It also
compares two generic conversions with identical wire tags and limits
of four and seven. Only the three valid inputs from five through seven
can distinguish them. Wasmi runs the witness returned by the solver.

The [array snapshot proofs](compiler_proofs/vector_extend/snapshots.rs)
decode the emitted byte and word stores before each constructor, compare
the sequence of host requests and inject a failure at every boundary.
They also check a helper with an input guard. Swapping the selected
return handle must produce a counterexample in each case. A separate
[Wasmi comparison](compiler_proofs/wasm.rs) checks the evaluator on the
last address of a page and on overflowing effective addresses.

## Rust SDK builds

The [CLI tests](sdk_build.rs) exercise package selection, Cargo feature
flags, explicit verification opt-out, fresh output selection and rejection
without replacing previous output. The [artifact suite](sdk_artifacts.rs)
constructs conflicting XDR, invalid signatures, a start function and
nonproduction imports. Run both with
`cargo test --locked --test sdk_build --test sdk_artifacts`.

[`make test-sdk`](sdk/run.sh) checks real Rust 2024 crates and two different
feature selections using [the same paired host](parity/tests/sdk_projects.rs).
The [instruction-level checks](compiler_proofs/pace.rs) cover the three
directly compiled exports, including a negative control that accepts ties.
A [second proof](compiler_proofs/adapters/grouped_entry.rs) checks the
integer validation used by [the five-lap demo](../../examples/pace/).
For a short run of at least three trailing `u32` or `i32` arguments of
the same type, the compiler can check all tag and reserved bits in one
branch. It does this only when the module can drop the unary validator
within its instruction budget. Every original check stays in proof replay.
Run `cargo test --locked --test compiler_proofs -- grouped_entry`.
The demo still returns `60000` for `middle(58000, 60000, 57000, 92000, 61000)`.
This change leaves the interface, authorization and stored data unchanged.
The parity, conversion, integer and Stellar suites also use the real Stellar CLI.
Each unmodified SDK package must produce identical bytes with `build-sdk`
and a direct Stellar build. `inspect-sdk --expect-spec` must accept both
sides of the comparison. The separate host and proof checks still apply.

### Recheck two storage proof regressions

`cargo test --locked --test sdk_syntax -- sdk_syntax::storage::` includes
two [negative controls](sdk_syntax/storage.rs). A generic function and a
raw key in one pass must invalidate an obsolete literal slot. An object
read back from the host can have a different relative handle even if
its tag and contents stay the same. The tests require the invalid
assertions to fail and also verify the corresponding valid properties.

Run `cargo test --locked --test typed -- generics::` for generic storage
helpers and `cargo test --locked --test sdk_syntax -- unwrap::` for the
SDK unwrap traits and earlier panic macro. The [compatibility tests](parity/tests/compat.rs)
compare the generated guests, including a replaced persistent key, a
heterogeneous vector, arithmetic overflow and exact error codes.
`cargo test --locked --lib -- projection::paths::` checks the source
partition for tied payloads. Z3 verifies that each input in the mixed
test is covered. The check is specific to this projection.

The [storage word proofs](compiler_proofs/ledger/words.rs) exercise
arbitrary replies and a swapped integer tag. Run
`cargo test --locked --test compiler_proofs -- ledger::words::`. The
[storage tests](sdk_syntax/storage.rs) cover earlier values, deletion,
equivalent serialized keys and checked projections. The
[borrowed service tests](typed/helpers/services.rs) verify the caller's
effects, including target capture and argument evaluation order.

### Check the collection proof model

Run `cargo test --locked --test sdk_syntax -- collection_words::`. The
[lazy read tests](sdk_syntax/collection_words.rs) compare optional and
unchecked reads with fallible reads at the same keys. They check that an
invalid first element is distinct from a missing one, that a later write
can replace it and that an unread suffix cannot invalidate the result.
The [host tests](parity/tests/vectors.rs) send a malformed outer page at
every position and an invalid item inside an otherwise valid page.

Run `cargo test --locked --test sdk_syntax -- sdk_collection_words_` to
check array and slice annotations, private calls, mapper execution order
and the distinction between `Some(Void)` and its SDK representation.
`make test-host` also runs the [wire checks](host/tests/values/wire.rs).
They call the same [guest](host/tests/values/wire/guest.rs) through
the native SDK and direct Wasm, then compare serialized XDR with
explicit expectations. The helper checks retain the original arguments
when an insertion mutates a later key. The direct Wasm probes cover a contract
record and relative object handles in this version of the host.

Run `RUSTUP_TOOLCHAIN=1.96.0 RATTLE_STORAGE_ORDER=1 make test-host` with
Stellar CLI to compare [eager storage defaults](host/tests/values/wire/storage_order.rs)
against optimized Rust Wasm as well. Each guest measures handle distances
within one call. The SDK's `get_payload()` also includes the low tag byte.
The comparison checks the handle distance and the tag difference between
the selected type and the initial byte buffer. A hit selects the stored
object before allocating the unused default. A miss selects the default
itself. A value of the wrong type traps.
The test uses the SDK version and release profile from the host workspace.
The native SDK alone cannot check these guest-relative distances.

Run `cargo test --locked --test sdk_syntax -- sparse_direct_calls` for
early returns, function items, validation of receiver types, recursion,
auth, reads and writes. The [SDK comparisons](host/tests/values/wire.rs)
exercise [private and public calls](host/tests/values/wire/returns.rs),
[typed array and slice inputs](host/tests/values/wire/inputs.rs) and
[nested values](host/tests/values/wire/sparse.rs). Run
`cargo test --locked --manifest-path compiler/tests/host/Cargo.toml --test values -- wire::`.
Check for `(false, false, true)` on the void callback example and
`(true, true, 31, 47)` for `direct`. Direct calls can read both writes.
Returning the error word through the host instead must preserve the
last committed value for codes 7 and 91.

The [pre-rollback proof](internal/reply.rs) runs on the typed and decoded
frames. It checks immediate words and tags, error categories and a
propagated residual. An object read can receive a fresh relative handle.
This check uses the compiler's symbolic model. Run
`cargo test --locked --lib -- math::reply::tests`.

For an independent check, run
`cargo test --locked --test compiler_proofs -- lazy_reads:: --nocapture`.
The [eight read obligations](compiler_proofs/lazy_reads.rs) decode the
emitted Wasm, model arbitrary argument and selected element words, and
compare calls, packed results, return values and traps. The model supplies
the vector length or map membership and the host replies. It leaves the
host implementation outside the proof.

Run `cargo test --locked --test sdk_syntax -- services::` for the
[qualified calls](sdk_syntax/services/qualified.rs) and
[explicit SDK arguments](sdk_syntax/services/arguments.rs). These checks
compare direct compilation, including wrong receiver and type controls.
The Rust builds and host comparisons run separately in `make test-parity`.

Run `cargo test --locked --test sdk_syntax -- former_names::` to
check the [older SDK imports](sdk_syntax/former_names.rs), including
ambiguous names, storage access and the complete token interface. The
[guest comparisons](parity/tests/compat.rs) also exercise the short
symbol length limit and invalid runtime characters. The alias counts
stay separate from the documented methods.

For fixed-width XDR scalars, run
`cargo test --locked --lib --test sdk_syntax -- scalar_xdr xdr::tests`.
The [encoder comparison](internal/scalar_xdr.rs) checks each octet
against the pinned XDR library, including Void, signed extremes, booleans,
timepoints and durations. The [contract tests](sdk_syntax/scalar_xdr.rs)
require successful original values across the declared domains and
reject swapped byte positions or changed payloads.

For dynamic byte copies use
`cargo test --locked --test sdk_syntax -- byte_copy::`. The [byte tests](sdk_syntax/byte_copy.rs)
cover a borrowed source, offset overflow and partial replacement. The
[Wasmi replay](sdk_syntax/byte_copy/transfer.rs) checks the actual guest
memory transfers with empty, one-page and multi-page inputs.

### Check the batch dispatcher

Run `cargo test --locked --lib --test sdk_syntax -- batch_calls`. The
[public cases](sdk_syntax/batch_calls.rs) exercise changes to the predicate,
arguments, loop order and consumption condition. The [internal tests](internal/batch_calls.rs)
alter instructions on both sides of the Wasm decoder. A stale candidate,
a changed cursor or a missing deletion must fail. Use `make test-stellar`
for the [multi-swap port](parity/stellar/rules/atomic_multiswap.rules)
and its comparison with Rust.

### Check SDK imports and borrowed events

Run these focused checks with the pinned Rust toolchain.

```sh
cargo test --locked --test migration -- imports::
cargo test --locked --test interfaces -- qualified::
cargo test --locked --test sdk_syntax -- borrowed_events::
cargo test --locked --manifest-path compiler/tests/host/Cargo.toml --features parity --test qualified_names
```

The [migration cases](migration/imports.rs) check that an imported
implementation accepts the SDK environment and exports only the wire
arguments. [Interface cases](interfaces/qualified.rs) check path collisions,
nested references and declaration order. The [host comparison](host/tests/qualified_names.rs)
checks decoded entries against `soroban-spec` 30.1.0 and runs
[one implementation](host/tests/qualified_names/desk.rs) through a native
SDK contract and compiled Wasm. This last check compares call results
with `compile_unverified`. It makes no proof claim about the implementation.

The [borrowed event tests](sdk_syntax/borrowed_events.rs) inspect the
export and event XDR, replay valid rules and reject a missing authorization
check. Use [the paired cases](parity/#shared-arguments-and-event-shapes)
to check the published topics and payloads in the SDK host.

## Soroban verification

Follow the [verification guide](../verification.md) to build a complete
bundle, replay each expected solver outcome and compare two source versions.
For the Rust tests, start at the repository root with the
[prover resources](../README.md#build-the-compiler) and Z3 prepared.

Run `make verify-examples` for a complete local reproduction. It requires
`z3` on `PATH`, Python 3.11 or newer and the compiler toolchain. This
[driver](verify_examples.py) also compares the memory build to the CPU
receipt for each source and runs the linked fixture. Every invocation
must finish successfully. A witness query needs SAT, a violation query
needs UNSAT. To keep the bundles in a new directory, use
`python3 -B compiler/tests/verify_examples.py --out target/example-proofs`
after building the compiler. Use a fresh output path for each run.
`RATTLE` can name a different compiler executable.
The [release inventory check](../verification.md#check-the-reviewed-example-inventory)
also binds the ten module hashes and the method guarantees to a reviewed
record. It catches a lost promise even if both builds lost it and the
total counts stayed equal. The [reader test](../../release/tests/linked_replay.py)
uses temporary copies of real linked outputs to check eight changes.

```sh
cargo test --locked --test proof_scenarios --test proof_review --test linked -- --test-threads=1
cargo test --locked --test typed -- proof_library
cargo test --locked --lib -- linked:: token::tests
```

- [Example scenarios](proof_scenarios.rs) check both optimization targets,
  121 exported entries across five contracts and negative cases with a
  specific expected reason. A parse failure cannot satisfy a semantic test.
- [Language checks](typed/proof_library.rs) separate existential cases,
  first failures, alias-aware bounds, conditional replies, lifetime changes
  and contract-wide preservation. A newly added writer must preserve the
  invariant even outside its local success promise.
- [Review tests](proof_review.rs) exercise the [three example files](../../examples/proof-review/),
  old versus new domains, incomplete or altered evidence and case replay.
- [Linked CLI tests](linked.rs) verify the source and CPU bindings.
  [Transition controls](internal/linked.rs) change a target, an
  authorization child, an event schema and a retained share debit.
  [Profile tests](internal/token_profile.rs) check event and positive-case
  requirements separately from the implementation's own promises.

The full coverage gates are separate from the number of rules or examples
proved. Run the [coverage command](#compiler-coverage) after batching the
changes. A successful CLI test invokes the actual upstream prover on a
supported local host.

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

[Fixed arrays](typed/arrays.rs), [slices and ranking](typed/slices.rs),
[split views and chunks](typed/slice_parts.rs), [detached ends](typed/tails.rs),
[selection and disjoint access](typed/partitions.rs)
and [pattern checks](typed/patterns.rs)
exercise indexed updates, callback captures, non-exhaustive matches,
guard retries, nested alternatives and loop exits. Wrong postconditions
must fail. The [paired fixtures](parity/#callbacks-and-batch-processing)
also run on independent hosts.

[Module resolution](sdk_syntax/modules.rs), [contract traits](sdk_syntax/traits.rs)
and [generic specializations](typed/generics.rs) have positive and negative
checks. One test compares a polymorphic program byte for byte with its
two manually specialized functions. [Local dependency tests](migration/dependencies.rs) check shared traits, renamed packages, deduplication, path limits and cycles. [Migration tests](migration.rs)
verify a multi-file contract after inlining and reject escaping or
ambiguous module paths before creating the output directory.
Run `cargo test --locked --test migration --test sdk_syntax -- lint_`
to compare a migrated multi-file project, a generated client and stacked
SDK attributes. Lint levels leave the Wasm unchanged, the original Rust
files stay intact and edited spec documentation changes the bytes.

[Function tests](function.rs) compare the full module with the one used for a
selected entry. They exercise calls through helpers, other public entries,
external boundaries, failed grouped conditions and branch and loop coverage.
A passing entry beside a broken one must verify alone. The full check must
still reject the file. Neither check may publish partial proof artifacts.

After `make compiler`, run `cargo test --locked --test function -- --test-threads=1`.
The [plugin tests](../../plugin/tests/run.sh) also check source discovery
with `--function` and the [package test](package.sh) runs a grouped proof
using the single-file executable.

### Check SDK boundaries

Run `cargo test --locked --test sdk_syntax -- boundaries` for the
[client conversions](sdk_syntax/conversion_boundaries.rs),
[event ownership](sdk_syntax/event_boundaries.rs) and
[range forwarding](sdk_syntax/range_boundaries.rs) cases. These include
incorrect return properties and invalid types that must be rejected.
The [mixed-value checks](internal/stored_words.rs) ask the solver to keep
the known branch's void and error tags even if a nested decision reaches
the proof engine's expansion limit.

## Replay the stored counterexample queries

After `make test-parity test-stellar test-sdk test-integers test-conversions`
with the same compiler, run `make replay-proofs` with the Z3 command on
your path. The [replay runner](parity/resources/replay.py) checks all
179 annotated modules, including one verified pace module shared by two
comparisons. It checks the archive against exported methods, module and
specification hashes, then requires one `unsat` result per query. It runs
two solver processes at a time with a 60-second limit per query. Use
`python3 -B compiler/tests/parity/resources/replay.py --jobs 1` for a
serial replay. Use a [single local bundle](../README.md#replay-a-proof-bundle)
for a smaller check. The separate Rust SDK builds and automatically
migrated sources contribute no additional proof claims.

### Network simulation

Use the [RPC comparison](parity/resources/rpc/) after the SDK and host
checks. It uses a dedicated standalone network, local setup transactions
and unsigned invocation simulations. Its offline audit and resource-weighted
report read the recorded RPC responses. Keep the ledger settings and
compiler digest with the results.

To check simulated memory and CPU on protocol 30, follow the
[Colibri Rust Quickstart comparison](parity/resources/rpc/colibri/).
It pairs each response with the stock RPC, checks the ledger headers
and keeps applied setup diagnostics out of the invocation totals.
The Rust network test is opt-in and outside compiler coverage.

## Compiler coverage

The [SEP-41 example](../../examples/sep41/) adds several checks.
[ABI tests](sdk_syntax/abi.rs) pin the automatic build labels and verify
all documented exports. `make test-sep41` builds OpenZeppelin once and
runs the [paired host test](host/tests/sep41.rs) with each Rattle
optimization setting. It checks the Wasm interface, build metadata,
eleven proof queries and the Colibri client's transaction plans locally.
The host exercises muxed transfers, expiry, failed authorization and
rollback. The example also includes a separate decoder for replaying
saved Testnet receipts. These tests never sign or submit transactions.

`make test-release` includes the offline example tests. In CI,
`ruby release/tests/workflow.rb` also checks that every validation job
gates publication and that both replay runners receive the expected
files. Run that check locally with Ruby, its YAML library and jq.

Run `cargo test --lib soroban::backend` for the private record, key,
error, XDR and page tests. The [page tests](internal/page.rs) check the
precise exports that allocate, the transitive helper graph and replay
against an incorrect optimization objective. [Typed builds](typed_build.rs)
exercise the two command-line choices and a changed manifest. The
[arithmetic proofs](compiler_proofs/README.md#checked-signed-arithmetic)
include tagged overflow and fallback decisions. For the paired SDK
check, build the [same source](../../examples/sep41/token.rt) separately
with `--optimize-for cpu` and `--optimize-for memory` and set
`SEP41_ARTIFACTS` to each corresponding directory. The suite covers
replaced and malformed metadata, zero and maximal muxed identifiers,
boxed amounts and self-transfers at the signed limit.

The coverage target needs [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and the matching `llvm-tools-preview` component. It runs the full compiler tests serially so local Rattle instances do not compete for resources. The Rust compiler and prover must be usable from this shell.

```sh
make compiler
make coverage
```

The coverage build reuses `target/prover` through a link. If the check finds a stale copy under `target/llvm-cov-target/prover`, move that directory aside and run `make coverage` again.

Read the `TOTAL` row. The gate requires zero uncovered **lines** and
**functions** even if a percentage rounds to 100%. LLVM regions are a
separate metric and include individual expressions, such as error propagation
with `?`. The gate covers the compiler's Rust crate. It does not measure
the separate SDK test workspace, shell scripts, bundled upstream binaries,
every branch or the completeness of any specification.

[`protocol.rs`](protocol.rs) checks every production import against the upstream macro and round-trips all 26 type discriminants and six spec entry kinds. [`capabilities.rs`](capabilities.rs) builds complete modules with both proof checks, compares their bytes to unverified builds and checks for saved queries. [Negative tests](typed/) exercise malformed declarations, arithmetic, storage aliases, guard coverage and effect mismatches.

The [host adapter proofs](compiler_proofs/host_abi.rs) decode all 200
exports of the [SDK probe](support/catalog.rs). For arbitrary input words
and independent host replies or traps, they check the call order, raw
arguments, tag guards and returned word. Wasmi replays two mutations to
the storage write path. The host operations themselves remain opaque.
The [runtime inventory](#runtime-inventory) checks the real host separately.

The [example rule tests](example_rules.rs) change a function body in memory while keeping its specification intact. They require the modified code to compile and the Wasm check to reject it. The cases cover diverting a vault deposit, issuing shares for a zero deposit, issuing one extra share for a positive deposit, using the wrong royalty denominator and violating recovery approvals or spending limits.

The [SDK syntax tests](sdk_syntax/) cover declarations, host handles,
storage type inference, update callbacks and error messages. The
[guide tests](guides.rs) extract five contracts from the language guide
and run a verified build for each. The [numeric fixtures](fixtures/legacy/)
preserve the original language and an upgrade path for the counter.

## Check optimized operations

Use `cargo test --locked --lib soroban::backend::` for the planner and
emitter regressions. These include [private words](internal/packed.rs),
[ordered maps and sets](internal/ordered.rs), [terminal byte results](internal/terminal_bytes.rs),
[direct and fallible collection reads](internal/endpoints.rs) and
[page allocation](internal/page.rs). Each test runs on local data.
Run `cargo test --locked --test typed tuple_regression` to exercise
[raw host calls](typed/conversions/tuple_regression.rs) with different
object table positions under both objectives. The length stays fixed,
invalid tuple shapes fail before edits and an empty byte pop retains
the host bounds error. Run `cargo test --locked --test sdk_syntax signed::`
to check the corresponding SDK getter in the signed account proofs.
Use the [RPC harness](parity/resources/rpc/) to measure the transaction
resources for unchanged SDK inputs on a configured network.

The [indexed key tests](internal/indexed_pairs.rs) cover collisions and
failed construction. The [storage tests](internal/established.rs) keep
TTL updates in order. [Map views](internal/page_views.rs) check required
members even when an accessor returns just one field. The [vector edit
tests](internal/vector_edits.rs) cover invalid replacement indices,
appends, cold constructors, repeated paths and direct host calls.
The [product matrix](internal/product_words.rs) runs the bounded signed
multiplier on the Wasm engine. See [wide SDK proofs](compiler_proofs/README.md#wide-sdk-values)
for the separate symbolic checks and their assumptions.

Run `make prove-core` for the [independent Wasm checks](compiler_proofs/).
The [word tests](compiler_proofs/adapters/word.rs) check clamping at
each narrow width. [Tuple checks](compiler_proofs/wide/tuple.rs) inspect
both output words, including the first failure. The
[integer tests](typed/numbers.rs) check constant masks and edge values.
Independent checks cover [both rotation directions](compiler_proofs/wide/rotate.rs),
[rounding and distance](compiler_proofs/wide/distances.rs) and
[wide square root](compiler_proofs/wide/root.rs). Other kernels check
[record snapshots](compiler_proofs/adapters/aggregates.rs), [UTF-8 boundaries](compiler_proofs/linear/utf8.rs)
and [mutable views](compiler_proofs/linear/views.rs). These checks apply to
the indicated compiler paths and the stated host assumptions.

## Compare compiled contracts

Run `SDK_TOOLCHAIN=1.96.0 make test-parity test-conversions` to exercise
all [15 SDK enum variants](parity/#sdk-types-and-variants). The direct
and migrated address and error cases require distinct outcomes for four
variants. The conversion harness checks both directions with `Val` for
the other 11, including the discriminator and complete payload.

The [Rust and Rattle suite](parity/) uses two Wasm builds for each pair.
It checks the published interface, results, failures, rollback, authorization,
events and ledger entries. Transaction simulation also compares the actual
keys requested, including reads that leave the final ledger unchanged.
It checks proposed writes and events even when a missing signature blocks
the direct call. The runner compares costs for successful and rejected
calls, probes malformed and nested arguments, and records each module’s size.
The [reporter](parity/resources/) reads existing results with `make resources`.
Open `explore.html` beside the resulting Markdown file to filter the
43 direct, simulation, allocation, rent and fee fields plus two separate
test-host diagnostics. Select a host cost
such as `WasmInsnExec` to inspect its CPU charge by method. Check
`tradeoffs.csv` for calls with savings on one field but increases on
another. Reports compare the normalized pre-call ledger and the request
on both guests. They also recompute every component of the SDK estimate.
These checks run locally. `make test-release` tests aggregation, ledger
and request pairing, fee arithmetic, Wasm memory and parsed code costs.
[First-installation checks](parity/resources/#simulate-the-first-upload-of-each-module)
compare the uploaded XDR and all ten parsed module inputs in an empty
local ledger. They never contribute samples to invocation totals.
The [resource guide](parity/#read-resource-measurements) explains the
invocation counters, local fee estimates and the cost of direct execution
and simulation. It breaks down rent for code, persistent data and temporary
data. The [trait check](parity/#named-sdk-items) separately verifies all
48 required and provided SDK method declarations.

For this suite, prepare the [SDK toolchain and Stellar CLI](parity/#run-the-suite).
The [catalog](parity/catalog.txt) tracks the public method inventory separately
from compiler coverage, host imports and compatibility with an application.

## Stellar SDK host

The [test workspace](host/Cargo.toml) has its own lockfile. It uses the SDK's test utilities, which require newer Rust than the compiler. This keeps the runtime and test dependencies separate. A tested setup uses Rust 1.88.0 for the compiler and 1.96.0 for the SDK tests.

```sh
RUSTUP_TOOLCHAIN=1.96.0 make test-host
```

The SDK host runs the Wasm compiled from the examples. It provides contract storage, authorization trees, events, rollback and a Stellar Asset Contract. Some success cases use the host's authorization recorder. Explicit missing and mismatched authorization cases test rejection.

The [native comparison](host/tests/native/) uses the eleven
[standalone Rust SDK projects](host/guest/). The [host build script](host/build.rs)
embeds their Rust code into the test crate. For two smaller compiler
fixtures, [storage](fixtures/sdk_storage.rt) and [releases](fixtures/sdk_releases.rt),
it removes proof annotations. The [Wasm comparison](parity/) builds the
eleven Rust SDK projects directly with Stellar CLI. The [credits](../../examples/credits/),
[timed pickup](../../examples/pickup/) and [shipping](../../examples/shipping/) demos also check that the host
loads the exact verified file.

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
- **144 example entry points.** The [example suite](host/tests/entrypoints/) reads the public interface of each of the eleven working modules, including constructors. It requires a successful host return for every listed method on the right contract. Failed or rolled-back calls do not count. The intentionally rejected examples have separate negative tests.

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
   RUSTUP_TOOLCHAIN=1.96.0 stellar contract build --locked --optimize=true --out-dir "$OZ_WASM"
   ```

2. In the same shell, return to this repository. Use `OZ_WASM` on its own so the runner reuses those binaries.

   ```sh
   make test-openzeppelin
   make test-openzeppelin-clients
   ```

The [runner](openzeppelin.sh) reads local Wasm and skips library crates.
It writes test contracts to a temporary directory. Set
`RATTLE_OZ_CARGO_TARGET` to reuse an existing SDK Cargo target when
building the policy guest, for example `"$PWD/target/stellar/cargo"`
after `make test-stellar`. The default is `target/parity/cargo`. The
reference Wasm and policy still have separate build inputs. No keys
or deployments are involved.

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
