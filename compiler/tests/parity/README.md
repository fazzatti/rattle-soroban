# Compare Rust and Rattle contracts

`make test-parity` uses two independent compilers, runs their Wasm in
separate Stellar hosts and checks the same calls against both. It repeats
the comparisons on the output of `rattle-soroban migrate`.

Start with [Rust](arithmetic/lib.rs), [Rattle](arithmetic/contract.rt)
and [the tests](tests/arithmetic.rs) for a small example. The [RWA](tests/apps/rwa.rs)
and [vault](tests/apps/vault.rs) tests exercise multiple contracts,
authorization and balances over a sequence of calls. In the
[combined comparison](tests/apps/vault/rwa.rs), a vault holds participation
units governed by a separate policy contract. The test checks that a
holder can receive shares before enrollment. An ineligible redemption
must roll back both the share burn and the change in supply. Repeating
the same call with an eligible grant pays the holder. See the
[vault example](../../../examples/vault/#use-participation-units-as-the-asset).

## Run the suite

Use the [compiler build requirements](../../README.md#build-the-compiler)
and [Stellar CLI](https://developers.stellar.org/docs/tools/cli/install-cli)
30.1.0. The Rust SDK guests use Rust 1.96.0 with `wasm32v1-none`. From the
repository root, prepare the SDK toolchain once.

```sh
rustup toolchain install 1.96.0 --profile minimal --target wasm32v1-none --component rust-docs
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
Set `RATTLE_PARITY_COMPACT=1` to discard temporary Rust guest build
products before building the host tests. Both modes check source and
method inventories before running the proofs and keep the same reports.

To repeat one scenario using the last successful builds, run this command.
Run the full suite again after changing a guest or the compiler.

```sh
CARGO_TARGET_DIR="$PWD/target/host" cargo +1.96.0 test --locked \
  --manifest-path compiler/tests/host/Cargo.toml --features parity \
  --test parity -- --exact arithmetic::signed_remainder_follows_the_dividend
```

## Storage key encodings

Run the [records pair](records/contract.rt) with the [host checks](tests/records.rs).
`reserve` writes an enum key, reads through its equivalent tuple and
returns the reserved number. `by_parts` then retrieves it through an SDK
vector. A different case in the tag, a different amount or omission of
the receipt's void field must miss. `index` stores a boolean under a record.
`by_fields` distinguishes a stored false value from a missing map key.

`replace` writes 1 under a `u32` and then writes `n` under a caller's `Val`.
The second write can overwrite the first. The tests compare the returned
value and ledger contents for the same number with several SDK tags.
`label_keys` writes a Rust string slice and a byte array in temporary storage.
Calling with the bytes for `Code` and 89 returns `(89, 7)`. These examples
write to separate test contracts and do not request authorization.

[Mixed storage values](../../soroban.md#read-a-stored-value-as-a-different-type)
exercise typed and raw views under short and long symbols. Run the
[compatibility checks](tests/compat.rs) for a stored `Void`, rollback on an
incompatible projection and a wrapping callback update. The generic reader
borrows persistent storage. The [treasury](tokens/lib.rs) borrows an
SDK client and checks the original balance and allowance replies.

[The buffer tests](tests/buffer.rs) check saved bound pairs with valid,
empty, reversed and overflowing endpoints. [The vector tests](tests/vectors.rs)
also consume one element from an inclusive range before slicing.

## Callbacks and batch processing

The [choices pair](choices/contract.rt) compares eager and lazy arguments,
captured mutations, error translation, labels and local returns. The
[streams pair](streams/contract.rt) checks traversal order, checked sums,
short-circuiting and malformed elements. For example, `head` stops after
two valid values even if the third has the wrong wire type. Propagating
iterator errors and storing results come together in the
[shipping example](../../../examples/shipping/). The
[paired tests](tests/apps/shipping.rs) include missing authorization,
a lower budget and independent account keys.

The [duets pair](duets/contract.rt) combines two inputs with `zip` and
`chain`. Its [tests](tests/duets.rs) compare totals, order, callback counts,
overflow and malformed trailing elements. `history([1, 2], [3])` returns
`(66, 162)` by accumulating digits in base seven in each direction. All
five operations use only their inputs.

The [trails pair](trails/contract.rt) and [tests](tests/trails.rs) cover
reverse positions, tie breaking, comparisons with unequal lengths, lazy
callbacks, allocation and buffered items. `queue(4, 2, 7)` returns
`(4, 4, 2, 7, 3)`. The first two reads peek at the same entry. The
inspection callback sees exactly three items. These are local operations
with no authorization, event or storage effects.

The [backlog pair](backlog/contract.rt) uses Rust's `alloc` feature.
Its [tests](tests/backlog.rs) check computed and fixed-size sequences,
unchecked caller indices, order after `swap_remove` and independent
clones of byte and word buffers. `undo([], 0, 42)` returns `(42, None, 0)`.
Position one on that empty input traps. For `snapshot([0x41], 0x123)`,
the original byte stays `0x41` and the copy has `[0xbe, 0x23]`. These
changes are local to the invocation.

The [offcuts pair](offcuts/contract.rt) and [tests](tests/offcuts.rs)
detach a prefix or suffix in place. `inside(2, 3, 4)` returns `(3, 1, 2)`
after three writes to disjoint parts of one array. The comparisons also
exercise empty intervals and both failed and successful inclusive cuts.

The [array pair](arrays/contract.rt) and [host checks](tests/arrays.rs)
exercise typed lengths, shared and consuming iteration, callback order,
checks before indexing and conversion to SDK bytes or vectors. The
[patterns pair](patterns/contract.rt) uses Rust 2024 let chains. Its
[tests](tests/patterns.rs) distinguish guard retries on overlapping
patterns from evaluating the scrutinee twice. `retry(3)` returns `(2, 3)`.
See [the language guide](../../soroban.md#patterns-and-guards) for limits.

[Slice checks](tests/slices.rs) cover exclusive borrows, dynamic ranges,
overlapping copies and invalid bounds. [Mosaic](tests/mosaic.rs) exercises
disjoint writes, flat row order, ASCII byte views, sliding windows and
chunk remainders through `usize::MAX`. `grid(2, 3, 5)` returns
`(7, 1, 6, 7)`. [Ranking checks](tests/ranking.rs)
compare the exact search probes, comparator counts, duplicate and missing
keys, signed order, tie breakers and updates through projected receivers.
`locate(3, 6)` returns `(true, 3, 1, 4)` on the pinned toolchain. The
[language guide](../../soroban.md#slices-and-ranking) explains how the
last two positions identify the entire group of matches.

[Bands](tests/bands.rs) observes callback order and short circuits on
adjacent runs, leading and trailing delimiters, forward and reverse limits
and mutable splits. [Pivots](tests/pivots.rs) checks the chosen side of
ties, comparator calls, all three write-back paths and the precedence
of two possible errors on disjoint access. `assign(0, 0, 99)` returns
`(3, 5, 7, 2)` since the first overlap stops the check before index 99.

The [directory pair](directory/contract.rt) checks ordered SDK values,
capture state across calls, inferred widths and a transfer between two
borrowed locals. The [host tests](tests/directory.rs) exercise short and
long symbols, signed keys, absent funds and full destinations. The
[removal tests](tests/removal.rs) use a saved `Option<()>`, two independent
record fields and duplicate keys in a computed map initializer.
Neither example writes to storage.

The [journal pair](journal/contract.rt) uses an SDK alias in all five
declaration attributes. A successful credit returns the same total
observed in storage and in the published event. A credit above 50
must preserve the old value and return error code 7. The
[tests](tests/journal.rs) check both outcomes.

The [module pair](modules/contract.rt) checks re-exported records, aliases
and two same-named regional helpers. The [trait pair](traits/contract.rt)
compares inherited and overridden defaults with the SDK’s generated
exports. The [trait comparisons](tests/traits.rs) check the raw bytes of
the 92-byte default schema and two 80-byte schemas, including the
constructor. Calling `setup(7)` on both sides must build two one-element
argument lists without calling a peer. The [generic helpers](generics/contract.rt)
exercise fixed widths,
checked sums, named iterator callbacks and SDK containers. Their three
host test files check boundaries in both annotated and migrated builds.

The [fee macros](macros/lib.rs) bind their own subtotal. The
[tests](tests/macros.rs) check that the caller keeps its value and that
a generated write preserves an instance maximum. The [receipt guest](receivers/lib.rs)
updates a local counter before a failed debit. Both attempts must appear
in the [returned record](tests/receivers.rs).

The [wallet preview](wallet/lib.rs) decodes two identifiers and three
amounts, then encodes the two new balances in the opposite account order.
An [independent check](tests/wallet.rs) carries or borrows one byte at
a time. Short and oversized packets have different contract errors.
No funds or authorizations are involved.

### Conversions, event data and token implementations

The [extension tests](tests/extensions.rs) compare recoverable `Val`
conversions, malformed XDR, lazy unwrapping, event projections and the
order of seeded draws. The [map tests](tests/eventmaps.rs) compare the
SDK's sparse default with dense data and a topic-only event. The
[argument tests](tests/builders.rs) check `contractargs`, automatic
builders and all seven serialized-size constants.

The [token tools guest](token_tools/contract.rt) uses `soroban-token-sdk`
30.1.0. Its [tests](tests/token_tools.rs) compare all seven SDK event
layouts, including muxed IDs. Metadata reads after a failed change must
return the previously accepted decimal count and both original strings.
Run `make test-parity` with the [pinned toolchain](#run-the-suite).

[Timed pickup](../../../examples/pickup/) puts two payments in custody
and applies a strict cutoff. The [paired calls](tests/apps/pickup.rs)
check the signed nested deposit, a failed transfer to a frozen recipient,
retry, independent sender namespaces and retained closed receipts.

[Workshop credits](../../../examples/credits/) implements `TokenInterface`.
Its [scenarios](tests/apps/credits.rs) include rollback after the first
write, the last permitted ledger, address aliasing and authorization.
The [adapter tests](tests/asset.rs) exercise each `StellarAssetInterface`
method with a native asset. This fixture allows non-root authorization
recording in the test host. The adapter's first-call binding is for tests only.

### Shared arguments and event shapes

Compare [the SDK implementation](eventmaps/lib.rs) with its
[annotated version](eventmaps/contract.rt). `fill` takes shared
references to the seller and amount. The [host tests](tests/eventmaps.rs)
first deny authorization, then allow it and inspect the event. The two
prefixes, seller, offer 37 and part 2 occupy five topic positions.
The amount remains a plain `u32` payload.

`page` publishes the `orders` prefix followed by twelve consecutive IDs.
Starting at `u32::MAX - 11` succeeds. Advancing the start by one makes
the last addition overflow and the call must fail. `reset` publishes
one topic and void data. The [declaration tests](../sdk_syntax/borrowed_events.rs)
also reject a fourteenth topic, a third prefix and mutable event fields.

### Local Wasm imports

The [file pair](files/) pins the rate contract by digest and exercises
its generated client, argument tuple and Wasm bytes. The separate
[imported implementation test](../host/tests/qualified_names.rs)
uses the same file to implement `rates::Contract` in a new contract.
It compares native SDK calls with compiled Wasm. The
[name resolution tests](../interfaces/qualified.rs) cover Rust module
paths that would otherwise create two types named `Quote`.

### Drawing a byte range

The [random contract](random/lib.rs) uses the same seed for two
[host comparisons](tests/random.rs). `batches` draws a six-byte array
and fills a four-byte array. `window` fills a selected range of an
eight-byte buffer. Moving a six-byte range must move the same six
bytes, keep every other byte at 165 and leave the next generated
`u64` unchanged. The tests also compare empty ranges, a full buffer
and invalid bounds. The [rules](random/contract.rt) check the outer
bytes when untouched and the traps on invalid bounds.

### Extending SDK vectors

The [vector pair](vectors/lib.rs) distinguishes a handle copy from
iteration. `merge` extends a queue from a shared second vector.
The [host cases](tests/vectors.rs) put a boolean in a vector declared
as `Vec<u32>`. It survives in the untouched prefix and causes a trap
in the suffix being read. `newest` reverses up to three pages with
`Vec::from_iter`. A page must be a vector, but its contents remain
unread. `tickets` checks the order of duplicates and filtered items
and verifies that an earlier snapshot is unchanged.

### Copy a runtime byte patch

[Buffer](buffer/lib.rs) copies the initialized part of a bounded SDK
buffer into a destination. The [host comparisons](tests/buffer.rs)
check an empty patch, zero filling, overwrite with a surviving suffix,
capacity and offset overflow. The [independent Wasmi fixture](../sdk_syntax/byte_copy/transfer.rs)
checks the transfers across memory-page boundaries. These operations
are local, with no required authorizations or ledger writes. The [SDK
examples](../../soroban.md#collections-and-bytes) distinguish overwrite,
insertion and appending.

## Linked redemption

The [regulated vault fixture](tests/apps/vault/rwa.rs) exercises the
Rust and Rattle contracts on independent SDK hosts. It checks refused
redemptions, state after each refusal and an eligible retry, including
partial and full amounts. For the separate symbolic claim, from the
repository root run

```sh
out=$(mktemp -d)
rattle-soroban verify-linked examples/regulated-vault.toml --smt-dir "$out/scenario"
python3 -B compiler/tests/parity/resources/replay.py --linked "$out/scenario" examples/regulated-vault.toml
```

Use Python 3.11+ and a local Z3 executable. Keep the manifest next to the
pinned sources. Inspect the [initial state and assumptions](../../verification.md#link-the-regulated-vault)
when changing either the host fixture or a linked participant. A fresh
host run and the proof replay check different parts of the result.

## What must agree

The [runner](run.sh) builds 97 focused contract pairs and the eleven
[example modules](../host/public.tsv). Each public method in the two
inventories must be exercised, including the custom account callback.
Constructors run during registration. The [failed creation cases](../host/tests/support/creation.rs)
check rollback and a retry at the same address for missing inputs, an
unknown asset, a vault offset of 11 and oversized NFT metadata.

| Check | How a mismatch is detected |
| --- | --- |
| Focused pairs | Each pair has two complete sources, `lib.rs` and `contract.rt`. A [syntax check](tests/catalog.rs) removes verification clauses and compares printed Rust syntax. For migration only, the Rust reference also drops [parsed lint attributes](tests/catalog/migrated_source.rs) that migration discards. SDK attributes, macro input and executable statements must match. |
| Applications | [Standalone Rust SDK crates](../host/guest/) and the [public examples](../../../examples/) implement the same interfaces separately. Their bodies can differ. Neither build generates the other’s implementation. |
| Build | Stellar CLI 30.1.0 optimizes the reference after Rust builds it with SDK 30.1.0 and overflow checks. Each annotated Rattle build must pass both proofs and have the same bytes as its own unverified build. Supplying one binary for both languages is an error. |
| Interface | Sorted `contractspecv0` entries must agree, including names, types, error codes, events and documentation. |
| Metadata | Check the protocol, Rattle's `rattlever` and `sdkcompat`, and Rust's `rssdkver` against the pinned SDK. Compare all user metadata after separating these fields and Rust's `rsver` and `cliver`. |
| Invocation | Both guests receive the same XDR arguments. Compare the full return value or host error. Most tests also check an explicit expectation or a separate state model. |
| State | Compare the complete test ledger and lifetimes, all recorded authorizations and event history, including failed events. This catches changes that survive a nested failure. |
| Simulation | On each pre-call snapshot, run the host's [transaction simulation](tests/simulation.rs) with the same seed. Compare outcomes, authorization, read-only, read-write and restored keys, proposed ledger changes, lifetimes, transaction sizes and emitted events. |
| Invalid inputs | Starting from a successful simulation, change one argument at a time. Match the precise error, authorization and footprint for missing or extra arguments, incompatible types and incorrect fixed byte lengths. |
| Resources | Compare entry counts, read and write bytes and event sizes. Every direct call, including a rejection, must stay within Rust’s measured CPU and memory. Each simulation has its own CPU and peak memory checks, including on malformed inputs. |
| SDK path | [`build-sdk`](../../README.md#build-an-existing-rust-sdk-project) selects each Rust package separately and must emit the same bytes as the direct Stellar build. `inspect-sdk --expect-spec` checks the annotated and migrated contracts against that reference. Structural agreement is checked before execution. |
| Migration | Compare the generated `.rt` files to the same Rust guests. They build with `--unverified` in this pass because generated code can need manual bounds or specifications. |

[Delegated account checks](tests/account.rs) use the same
[SDK companion](../host/support/delegate/src/lib.rs) on both sides.
A successful approval requires both signatures. The [Stellar account
comparisons](tests/stellar/account.rs) also use this Rust Wasm. This
keeps the program executing inside the reference host independent of
the Rattle compiler. The raw module and SHA-256 are in `support/`.
The [host suite](../host/tests/probe/delegates.rs) separately exercises
the [verified Rattle delegate](../fixtures/account.rt). To rerun the
paired checks from scratch, use `make test-parity test-stellar`.
The [upgrade comparison](tests/compat.rs) registers the second code hash
only after measuring the original contract. The shared replacement
still runs with the same code keys on both hosts.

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

This suite uses [40 contracts from Stellar](https://github.com/stellar/soroban-examples/tree/2c482d3eafba836731fcde04569bf07aeac0aeaa)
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
It compiles the original Rust files and compares the optimized bytes with
`build-sdk --unverified`. It then runs `migrate`, emits all 40 generated
`.rt` files with `--unverified` and checks their public interfaces against
the originals. The host compares calls on separate ledger snapshots.

For 19 of the 40 ports the runner requires a verified build directly
from the generated file. This covers 63 entry points, including both
versions of the upgrade example, all four TTL methods and the custom
type examples. The [starter rules](../../README.md#review-suggested-sdk-rules)
describe particular reads, writes, calls and results. Inspect them before
adopting a port. For example, the upgrade rules check which stored address
must authorize a change. They do not determine whether a given replacement
program is trustworthy.

The other 21 ports use [reviewed rules](stellar/rules/) covering 61
entry points. The [annotation script](stellar/annotate.py) fills each
pending rule slot once and saves a copy under `reviewed/`. All 40 ports
must pass both proof stages on the bytes executed in the host. Their
124 entries include 109 exercised exports and 15 constructors. To check
a review after `make test-stellar`, run this from the checkout root.

```sh
out=target/stellar/latest
target/debug/rattle-soroban verify "$out/reviewed/atomic_swap.rt"
```

The [swap rules](stellar/rules/atomic_swap.rules) require the minimum
prices, both authorization requests with each party's own arguments
and the six ordered transfers, including both refunds. The example does
not hold receipts or introduce a new schema. The [time-lock rules](stellar/rules/timelock.rules)
also check the claimant, time window and removal of the balance.
The [multi-swap rules](stellar/rules/atomic_multiswap.rules) use a
[first-success scan](../../soroban.md#match-a-batch-of-requests-to-offers).
Both minimum prices must hold before each attempted swap. A failed call
leaves the offer available. A success consumes exactly the matching
position. Check `proofs/atomic_multiswap/multi_swap.item.smt2` for the
two indices and `induction/multi_swap/` under the same proof directory
for the ten loop obligations. This checks which calls the dispatcher
attempts. The swap contract has its own rules for transfers and refunds.

The [one-of-many account](stellar/rules/multisig_1_of_n_account_contract.rules)
registers one signer per loop step. Check `__constructor.item.smt2` for
the proof over an arbitrary index and `__check_auth.smt2` for the lookup
and required host verification request. The tests trust the host's
interpretation of the signature.
The [account with an aggregate key](stellar/rules/bls_signature.rules)
also checks the initial key, domain and counter, the authorization on
increment and the stored inputs needed by the callback. Its rules treat
host computations as opaque. Runtime comparisons exercise the callback.

For the [modular account](stellar/rules/modular_account.rules), inspect
`proofs/modular_account/__check_auth.item.smt2`. The first loop must
check the entire signer snapshot before the second can delegate. Each
position must name the registered address and request its authorization
once. The [host test](tests/stellar/account.rs) exercises a registered
delegate and a missing registration.

The [signed account](stellar/rules/account.rules) uses two independent
indices and a local map. After `make test-stellar`, inspect these files
under `target/stellar/latest/proofs/account/`.

| File | What to check |
| --- | --- |
| `induction/__constructor/membership.smt2` and `count.smt2` | A missing signer adds a marker and increments the count. A duplicate or existing marker leaves the count unchanged. |
| `add_limit.smt2` | The current account must authorize the write to this token's limit. |
| `__check_auth.item.smt2` | Each credential uses a registered key, follows strict key order and supplies its own signature and the original payload to the host. |
| `induction/__check_auth/empty_map.smt2` and `__check_auth.context.smt2` | The per-invocation map starts empty. Each successful context respects the remaining limit and leaves unrelated tokens unchanged. |

The [mutation tests](../sdk_syntax/signed.rs) change a credential,
argument index or balance update and require a counterexample. The
[host comparisons](tests/stellar/account.rs) exercise actual signed
invocations, duplicate owners and the authority needed to add a limit.
See the [policy syntax and assumptions](../../soroban.md#signatures-and-a-per-token-authorization-policy)
for the distinction between ordered verification requests and the
host's decision.

The [liquidity pool](stellar/rules/liquidity_pool.rules) checks the order
and amounts of token requests, changes in shares and reserves, and the
minimum amounts on withdrawal. Repeated reads of a reserve before an
update refer to the same input. A successful swap reduces the purchased
reserve by the requested output relative to the balance returned by the
token contract. The rules do not prove a market price or a fee policy
outside these requests.

The [token rules](stellar/rules/token.rules) cover balances, minting,
burning, allowance use, transfers and an administrator change. A
self-transfer keeps its balance, even if the destination has a muxed ID.
An allowance remains valid on its final ledger. A lifetime permission
identifies the entry the method can extend. The host determines when
the entry is archived.

The [mint rules](stellar/rules/mint_lock.rules) cover a different policy.
The administrator can bypass the quota. For a successful non-administrator
mint, the permitted statistics key is scoped to the minter, asset,
epoch length and ledger epoch. The resulting usage must fit its limit.
A proof about outgoing requests relies on the host and called contracts
for signature checks, balances and rollback.

| Cases | What the tests check |
| --- | --- |
| [Storage and events](tests/stellar/basics.rs) | Per-user counters, contract errors, event contents, ledger types and lifetime changes. |
| [Expiry](tests/stellar/ttl.rs) | Exact extension thresholds, the last live ledger, restoration of persistent entries, the instance and the original Wasm code, and loss of temporary data. Simulation checks the concrete keys, disk traffic and write footprint. |
| [Signed swap](tests/stellar/assets/swap.rs) | Two contract accounts sign distinct transfer trees. Missing or incorrect consent must leave balances unchanged. A valid retry commits and reusing its nonces fails. |
| [Custom types](tests/stellar/types.rs) | Tuple structs, nested enum payloads, integer limits, options and byte arrays. |
| [Asset transfers](tests/stellar/assets.rs) | Refunds, rollback on a failed second transfer, offer prices, time locks and mint quotas across ledger epochs. |
| [Liquidity and distribution](tests/stellar/assets.rs) | Initial share pricing, both swap directions, withdrawal and claims under the same root. |
| [Contract accounts](tests/stellar/account.rs) | Signed callbacks, a changed amount, nonce reuse, registered delegates, thresholds and independent SDK signing examples. |
| [Shared interfaces and deep calls](tests/stellar/lifecycle.rs) | Independently migrated workspace peers share one client trait. Three instances of the same multi-contract guest check nested authorization. |
| [Standard token](tests/stellar/assets.rs) | Initialization, issuer changes, direct and delegated transfers, burns, expiry and the resulting metadata, event and ledger changes. |
| [Ethereum ABI](tests/stellar/ethereum.rs) | The original `eth_abi` guest keeps an identifier and returns a wrapping sum. We vary the tail length and check both short-input errors and the 128-byte staging limit. |
| [Lifecycle](tests/stellar/lifecycle.rs) | An imported addition, pause and resume, a deployed child with its constructor and different administrators before and after an upgrade. |

For `contractimport!` the runner builds the callee first. It supplies the
optimized SDK bytes at the caller's original relative path and compares
them with the full build later. The liquidity pool uses `num-integer`
0.1.47 for its integer square root. The token example uses
`soroban-token-sdk` 30.1.0. The shared interface is a Rust library with
no exports of its own.

The `alloc` and `eth_abi` packages enable the SDK's Rust allocator feature.
The latter uses `alloy-sol-types` 1.3.1 without default features.
The `alloc` port
can pass a captured range directly to a consuming loop. For this exact
[checked reduction](../../soroban.md#checking-an-unsigned-range-sum)
the emitted code computes the sum in one wider word. The
[host test](tests/stellar/basics.rs) checks small inputs, 4,096 items,
the last two successful counts and the first overflow under the usual
budget. At 92,682 items expect 4,294,930,221. At 92,683 expect matching
failures. The six `proofs/alloc/induction/sum/*.smt2` queries check the
starting state, loop test, checked operations, decreasing step, overflow
and exit. Each is tied to the digest of the executable.

The [Merkle distribution rules](stellar/rules/merkle_distribution.rules)
check the funding transfer and stored configuration in `__constructor`.
In `claim`, the [vector loop proof](../../soroban.md#checking-what-happens-after-an-sdk-vector-loop)
checks the current item and the unchanged input. The step makes no
ledger changes. After the loop, a successful call must request the exact
token transfer and mark the requested index as claimed. Inspect
`proofs/merkle_distribution/induction/claim/frame.smt2` for the step and
`proofs/merkle_distribution/claim.smt2` for the method. The
[host test](tests/stellar/assets.rs) funds 550 units, rejects each
altered amount, pays 200 and 350 units and rejects both repeat claims.

For an expired program, the [TTL tests](tests/stellar/ttl.rs) check the
exact restored code, instance and data keys. Both simulations must restore
the original program bytes, including the code on the first ledger after
expiry. The Rust and Rattle modules differ in size. Only after checking
the restored program against its own pre-call ledger entry does the
comparison subtract its encoded size from each side's byte totals.
The CSV files retain both raw values. Other traffic still has to match.

For the Groth16 [BLS12-381](stellar/rules/groth16_verifier_contracts_bls12_381_verifier.rules)
and [BN254](stellar/rules/groth16_verifier_contracts_bn254_verifier.rules)
ports, inspect `induction/verify_proof/` in each guest's proof directory.
`zip_base.smt2` checks the length guard, the seed and early failures.
`zip_pull.smt2` checks the inner iterator's stopping condition and
`zip_items.smt2` checks the selected pair. `zip_reply.smt2` checks that
the method forwards the final SDK Boolean. The [negative tests](../internal/zip.rs)
reverse SDK arguments, shorten the inner traversal and replace the reply
with a constant or its negation. Each change must fail verification.

The [two example verifiers](tests/stellar/verifier.rs) use the public
Gnark vectors from that revision, plus its Circom and Arkworks vectors
for BLS12-381. The runner checks each JSON digest before use. On each
guest we check the supplied vector, a mismatched public input and a
missing input. These are SDK interoperability cases. They do not assess
the underlying cryptography.

All 109 callable exports must succeed at least once. The host supplies
`__check_auth` in six contracts. The other 103 exports also receive invalid
argument probes.
The [reports](#read-the-output) for this suite appear under
`target/stellar/latest/` alongside the migrated files in `source/`.
Each row of `verified.tsv` names the migrated contract, method and SHA-256
of the guest that passed both proof stages. For example, match the digest
in the `ttl` row for `extend_persistent` to `rattle/ttl.wasm` and the header
in `proofs/ttl/extend_persistent.smt2`. The same directory contains
`model.rt` and `spec.json`. The [proof inventory](stellar/check_proofs.py) checks
the exact methods, saved sources, proof headers, induction files and guest
digests against the [required ports](stellar/verified.txt). For an indexed
loop over a caller's vector, the saved step must both check the type and
decode the raw `Val` selected from the expected argument at that index.
For example, the [two sides of a swap](stellar/rules/atomic_multiswap.rules)
must use their own positions. The delegated signer snapshot instead comes
from a typed host request. The local [package replay](../../../release/tests/replay.sh) also checks the
original module and rejects one with an extra custom section.

The SDK method inventory belongs to the
[paired fixture suite](#sdk-method-inventory).

### Rust dependency example

[Run the additional upstream project](stellar/ark/run.sh) at the same
pinned revision with `SDK_TOOLCHAIN=1.96.0 make test-ark`. The
[manifest](stellar/ark/guest.toml) includes external Rust libraries.
Both Stellar CLI and `build-sdk --unverified` must produce identical
optimized bytes and matching contract specifications. This is separate
from the 40 direct migrations above and uses their source checkout
option, `STELLAR_EXAMPLES`.

The [host test](stellar/ark/host.rs) records consumption in
`target/stellar/ark/budget.csv`. Both example inputs must fail because
they exceed the host's default CPU allowance. A second local diagnostic
run with a finite one-billion-instruction cap must return `false` and
`true` respectively. This cap applies only to those diagnostics. A
successful build here does not imply a successful network invocation.
Malformed outer values and empty proof fields have a separate check for
`WasmVm/InvalidAction` below the standard CPU limit on each build. The
test exercises SDK interoperation and leaves the library internals
outside the compiler proof.

### SDK workspace with an imported contract

Run `SDK_TOOLCHAIN=1.96.0 make test-sdk-workspace` to build the upstream
`privacy-pools` guest, its `lean-imt` and `zk` path dependencies and the
Wasm imported by `contractimport!`. The [runner](stellar/workspace/run.sh)
checks four source files and a [data-only fixture](stellar/workspace/SHA256SUMS)
from the migration suite's Stellar revision. It supplies a [reviewed workspace](stellar/workspace/workspace.toml)
with SDK 30.1.0 and `soroban-poseidon` 30.0.0. Upstream tools and test
dependencies stay outside the build. The `STELLAR_EXAMPLES` option also
works here. Each compiler invocation sees its own prerequisite Wasm.

Both the imported module and the main guest must have matching interface
entries and identical optimized bytes on the Stellar CLI and `build-sdk`
paths. Check `target/stellar/workspace/sha256.txt` after the comparison.
The [host test](stellar/workspace/host.rs) registers each pair on a fresh
ledger, rejects an unsigned admin update, checks a different caller's
failure message and accepts the administrator's change. After checking
insufficient funds and an unfunded deposit, it mints test tokens and
checks the first deposit's index, authorization tree, transfer, balances
and commitment. The guest transfers **1,000,000,000 raw units**, using
the amount in its executable source. No transaction leaves the local host.

The [funded withdrawal](stellar/workspace/README.md#privacy-pool) uses the
upstream fixture and real verifier. Check the wrong-root refusal, successful
withdrawal and replay refusal after replenishment. A separate prepared
ledger fixture reaches `TreeAtCapacity` after the transfer. The host must
roll back balances, tree and events. These are SDK path checks. The direct
port and proofs of the dependency implementations remain open.

## Rust core methods

The [witness map](core.tsv) lists the safe stable inherent methods of
`bool` (2), `Option` (44), `Result` (33), arrays (5), slices (107),
`MaybeUninit` (6), `Ordering` (9), `NonZero` (32), `Saturating` (18),
`Wrapping` (1), `ParseIntError` (1), `Utf8Error` (2), `char` (37) and `str` (65),
`Peekable` (6) and five range types (11),
plus required and provided methods of `Iterator` (61),
`DoubleEndedIterator` (5) and `ExactSizeIterator` (1). The
[inventory check](../integer_methods/inventory.py) reads the installed
Rust 1.96.0 core rustdoc. The map covers all 446 entries. A missing,
extra or duplicate method fails the check. This count includes deprecated
spellings available in the pinned toolchain. Use the current names in
new contracts.
The same [catalog checks](tests/catalog.rs) used for SDK methods require
the named call in both guests, the resolved receiver in the Rust MIR and
a successful host comparison of that export. The annotated and migrated
runs must write identical `core.tsv` reports.

The [MIR check](tests/catalog/mir.rs) recognizes `PtrMetadata` for the
length of an actual slice reference. It also checks specialized byte
slice and `MaybeUninit` implementations. [Scratch buffers](cells/lib.rs)
and [their tests](tests/cells.rs) distinguish indices of equal values,
a wrapped 32-bit position and a failed copy. [Byte iterators](codec/lib.rs)
and [their tests](tests/codec.rs) compare escaped bytes in both directions
and split incomplete, invalid and valid UTF-8 sequences.

[Choices](choices/contract.rt) covers fallback evaluation and error
translation. [Outcomes](outcomes/contract.rt) adds mutable references,
iteration, nested discriminants and [short-circuit checks](tests/outcomes.rs).
For example, the second entry of `[1,2,3]` ends the forward traversal.
The reverse traversal then adjusts the third entry to 5. A method
witness covers one application of a method. See the
[language limits](../../soroban.md#local-borrows-and-nested-results)
for supported types and reference forms. Primitive integer coverage has
its own [generated suite](../integer_methods/).

[Alphabet](alphabet/lib.rs) and [inscriptions](inscriptions/lib.rs)
compare scalar expansion, encoding, UTF-8 errors, byte boundaries and
edits to disjoint parts of a string. Run the [full scalar check](../unicode/)
separately. [Divisors](divisors/lib.rs), [counters](counters/lib.rs)
and [parsing](parsing/lib.rs) keep nonzero values, overflow policies and
conversion errors local. Their exported signatures use SDK types.

[Routes](routes/lib.rs) compares searches and split points. [Fields](fields/lib.rs)
compares the byte widths of individual fields and the byte positions of
non-overlapping matches. [Margins](margins/lib.rs) checks trimming from
both ends. These three guests take the big-endian bytes of a `u32` and
treat invalid UTF-8 as empty. For `0x2f612f2f` (`"/a//"`), `components`
returns 0, 1, 0, 0 and then 5 for a missing field. Its terminator variant
`chunks` omits the last empty field. The tests include non-ASCII whitespace,
overlapping delimiters and a bare carriage return.

[Spans](spans/contract.rt) retains a named result until a mutable pattern
can use both successful slices. [Slots](slots/contract.rt) specializes an
associated type for amounts and switches. [Chains](chains/contract.rt)
uses a boxed tail for a private list. The matching [proof checks](../compiler_proofs/specialization.rs)
exercise updates through a guarded mutable reference and a concrete local
trait projection. None of these examples require ledger access.

[Windows](windows/lib.rs) treats a ticket on a cutoff differently from
one past it, checks both directions at a single seat and retries an
adjusted fee without advancing the queue. [The conversion probe](../typed/conversions/probe.rs)
uses the guest target to check which primitive `From` and `TryFrom`
pairs exist. [Divisors](divisors/contract.rt) applies these conversions
inside a contract. This is a separate compiler check from the method count.

## Rust collections

The [allocation library map](alloc.tsv) covers all 285 safe stable
inherent methods on `BTreeMap` (31), `BTreeSet` (27), `Vec` (44),
`VecDeque` (54), `String` (35), `LinkedList` (20), `BinaryHeap` (23)
and `Box` (11), the three ordered map entry types (18), `PeekMut` (1)
and the methods defined by `alloc` for slices (12) and `str` (9).
The inventory checks the pinned library documentation and the source
module of extensions to primitive types. Inherited methods stay with
their defining type. [Assembly](assembly/lib.rs) checks order on tied
keys, [awards](awards/lib.rs) changes an occupied entry and cancels a
repriced bid, and [buffers](buffers/lib.rs) transfers a fixed receipt
between local owners. The MIR checks distinguish
Rust's `String` and `Vec` from the SDK types of the same names.
The [indexing contract](indexing/lib.rs) and [tests](tests/indexing.rs) cover repeated
keys, sorted output, ranges and removing entries while iterating.
[Batching](batching/lib.rs) and [its tests](tests/batching.rs) check
length changes, closure calls, filling from an existing range, filtering
and duplicate removal. [Reservations](reservations/lib.rs) compares capacity,
ownership transfers and pointer equality. [Ring](ring/lib.rs) exercises
wraparound, physical slice lengths and binary search across a split.
[Drafts](drafts/lib.rs) covers owned text, strict and lossy decoding,
byte offsets after edits and typed exports. [Editions](editions/lib.rs)
checks full case expansion, contextual sigma, replacement counts and
boxed conversions. [Handoff](handoff/lib.rs) models routing and invoice
removal. [Priority](priority/lib.rs) compares bid order, a changed root
and the observable layout after merging. [Transforms](transforms/lib.rs)
tests higher-order arguments and copied closure state. Each migration has to
reproduce the same `alloc.tsv`. These counts do not include arbitrary trait implementations
or other types in `alloc`.

## SDK conversions and errors

[Extensions](extensions/contract.rt) and the [paired checks](tests/extensions.rs)
exercise byte arrays, borrowed slices, UTF-8 labels and built-in errors.
`header(0x01020380)` must return all four bytes in order, the last three,
the original bytes as a `Val` and the decoded number. For `inspect`, three
bytes fail with `Value/UnexpectedSize` while a symbol of the same length
fails with `Value/UnexpectedType`. `require_header` aborts on either input.
`as_symbol` accepts a 32-character symbol literal. An invalid literal
aborts in the host even through `.ok()`. A string-valued `Val` instead
returns `None`. Check the original host error with simulation and the
normalized invocation error through the SDK.

`prefix` constructs a symbol using either `Symbol::new` or
`Symbol::try_from_val`. Check every length through 32, the switch to a
host object at ten bytes, the host's `Value/InvalidInput` at 33 and a
slice past the end. `ticket` converts `BytesN<4>` via `str::from_utf8`.
Replace the fourth character in `X0_A` with each ASCII byte. Only letters,
digits and the underscore succeed. The [paired tests](tests/extensions.rs)
also reject broken UTF-8 and well-formed text outside the symbol alphabet.
These methods neither change ledger entries nor require a signer.

`approval_tag(false)` returns the nine-byte symbol `authorize` and
`false` for `is_object()`. Passing `true` selects the invalid text
`-authorize`. Both guests must report `Value/InvalidInput` in simulation.
The [independent Wasm proof](../compiler_proofs/symbols.rs) checks both
branches from the argument tag through the host requests and tuple bytes.

`quote`, `queued` and `listed` check the difference between a valid
contract error, a rejected conversion and a missing entry. Reading an
unknown error with `try_pop_front` leaves the item in the queue.
`amount` and `next_amount` exercise signed and unsigned 64- and 128-bit
values, including small words, full-width objects and wrong input types.

[Fixed bytes](fixed/contract.rt) and [the paired tests](tests/fixed.rs)
check owned and borrowed `TryFrom<Bytes>`, network byte order, UTF-8 and
the exact widths zero, four and 32. An unchecked unwrap traps on a short
or long field. A fallible conversion leaves the caller in control.
[Generated error conversions](extensions/contract.rt) use both owned and
borrowed inputs. A contract error with code 3 is a declared price error.
A storage error with the same code must take a different path.

[Routing tests](tests/routing.rs) check ordinary and multiplexed destinations,
preserve unread items through `Val::from` and distinguish a wrong first
element from one later in the same vector. [Enum tests](tests/literals.rs)
check the order of SDK decoding. A truncated variant can still abort when
an earlier nested variant has an unknown name. The simulator reports
`Value/MissingValue` and the SDK returns `Context/InvalidAction`.

[Presence tests](tests/presence.rs) compare Rust's local `Some` and `Ok`
with their single-word representation on return or after storage. Check
the claim that `Some(Void)` is locally present before its field is
serialized, then absent on reading. A private record return, the fallback
of a missing instance key and the immediate result of `update` retain the
local variants. The next storage read sees only the SDK payload.
The [wire tests](../host/tests/values/wire.rs) also compare native SDK
and direct Wasm entry points for a vector lookup, a private call,
a direct call to another public method and a generated client. In the
[callback example](../host/tests/values/wire/returns.rs), a present slot
containing `Void` yields `None` to the callback. The local array passes
`Some(Void)` to the same function. See the
[run instructions](../README.md#check-the-collection-proof-model).
These host tests sit outside the paired benchmark denominator.

[Dynamic calls](tests/extensions.rs)
distinguish bad array replies, unrecognized contract codes and aborts.
[Client tests](tests/clients.rs) compare an aliased `Result` and a
literal `Result` against the same foreign error.

The [error proofs](../compiler_proofs/error.rs) check how the compiler
assembles and reads protocol error words. They cover the ten categories
and ten named codes, arbitrary contract codes, and rejection of malformed
input tags. This is a separate check from the inherent SDK method count.

## SDK conversion inventory

Run `SDK_TOOLCHAIN=1.96.0 make test-conversions` from the repository root.
The [generator](../conversion_methods/generate.py) reads the `TryFromVal`
page built by rustdoc for SDK 30.1.0 and `wasm32v1-none`. Of 387
implementations, 231 can be written with public contract types. It lists
the other 156 separately with the raw environment types they require.
For instance, the environment's `Symbol` and `soroban_sdk::Symbol`
have different implementations. The inventory uses the type links to
distinguish them. The inventory also pins the full declarations, generic
bounds, associated errors and resolved types. Replacing a signature at
the same total count or repeating an implementation fails the build.

The same gate compares 254 other direct implementations from the SDK
type pages. It verifies qualified names, declarations, generic bounds,
serialized widths and the pages on which each signature appears. It
deduplicates an implementation visible on more than one page.

| Inventory | Compared in a guest | Recorded separately |
| --- | ---: | --- |
| `TryFromVal` page | 231 | 156 raw environment implementations |
| [Other conversions](../conversion_methods/traits.py) | 86 | 250 raw environment and two uninhabited sources |
| [Other type-page operations](../conversion_methods/operations.py) | 133 | 34 markers and one raw environment trait. The 35 formatters have their own guests. |
| [Debug](../conversion_methods/debug_guests.py) | 35 | Tested under `alloc` and `hazmat` on Wasm |

The 86 include `From`, `TryFrom`, `Into`, `IntoVal`, `AsRef`, `AsMut` and
`Borrow`. The 133 include arithmetic through SDK adapters, comparisons,
cloning, defaults, iterators and random operations. The numeric and byte
wrappers are SDK objects. The underlying host algorithms stay opaque.
Generic blanket impls, auto traits and methods inherited from core have
no separate entry in this count. These inventories overlap the API and
use-case tests. Do not add their counts to estimate language coverage.

Open `target/conversion-methods` after the run.

- `inventory.tsv` maps `TryFromVal` witnesses to short signatures.
  `environment.tsv` lists the excluded types. `try-from-val.tsv` contains
  all 387 declarations. Each row records source, destination, scope, raw
  types, full declaration, associated error, method source, method
  signature and the short signature used by the other two files.
  The method column uses the implementation when rustdoc shows it
  (`impl`) and the required trait signature otherwise (`trait`).
  `traits.tsv`, `operations.tsv` and `formats.tsv` list other witnesses.
  `trait-inventory.tsv` and
  `operation-inventory.tsv` preserve the full declarations and classifications.
  `conversions.tsv` maps all 485 methods to their concrete samples. The last
  column for `cvop` is the right operand or `-` for a single input.
- `source` contains the 18 Rust packages. The optimized Stellar build
  and the explicit SDK build must have identical bytes. `migrated` and
  `annotated` contain the two direct inputs. Their Wasm must also be
  identical, and both compilers must export the same interface.
- `proofs` contains the [effect and output rules](../conversion_methods/rules.py).
  The direct compiler checks the empty storage read frame and an output
  vector of at most one item. An infallible operation must return one item.
  The cloned event publisher also declares the topic and data it emits.
- `conversions.csv` records [paired calls](tests/conversion_methods.rs).
  A singleton contains the encoded value, including a possible `Void`
  or `Error`. An empty vector signals a recoverable conversion failure.
  A trap cannot satisfy either expectation. Each signature must succeed
  on at least one input. The 901 calls include 84 recoverable failures,
  distinct handles for equal values, byte chunk boundaries and collections
  with elements of the wrong type. The [examples](tests/conversion_methods.rs)
  also compare authorization records with addresses, bytes and object-backed
  integers in their arguments. The relative object index is part of the
  expected text. For `xdr::ScError`, both owned and borrowed constructors
  are tested at zero, seven and `u32::MAX`.

This is one set of type arguments per generic implementation. In particular
the tuple witnesses use different `u32` values at each position. The
[additional tuple comparisons](tests/extensions.rs) check a mixed tuple,
short word buffers and the order of field errors. The claims on the
generated code do not imply a proof of arbitrary SDK implementations.

## SDK method inventory

The suite measures **583 of 583 current public inherent SDK methods (100%)**. It counts a
method once, even if several contracts call it. The denominator comes
from [fresh rustdoc output](tests/catalog/public.rs) for the locked
`soroban-sdk` 30.1.0 package and `wasm32v1-none` target.

The inventory includes nondeprecated inherent methods on documented
structures, enums, unions and type aliases. It includes generated methods
and re-exports. It excludes trait implementations, free functions, macros,
internal modules and raw XDR bindings. Witnesses include
[36 specification entries](specs/contract.rt) and [16 methods on `Val`](values/contract.rt),
including 13 raw operations and three representability checks.
Open `target/parity/public.txt` to see each method and its example. Any missing witness fails the gate.

The 572 base methods are joined by 11 optional methods. The [Cargo
check](tests/catalog.rs) pins the full feature set used by the guests.
One method comes from `alloc`, four from `hazmat-address` and six from
`hazmat-crypto`. [Address and service tests](tests/sdkextras.rs) compare
the two address variants, round trips, signature service responses and
host permutations with SDK parameters. These tests check the calls and
their return values. They make no claim about cryptographic properties.

Two independent checks protect this count.

1. The [source scan](tests/catalog.rs) accounts for all [449 core methods](catalog.txt)
   on 42 types, including the numeric and fixed-width SDK wrappers.
   `BytesBuffer.as_slice` is reachable through `Bytes::to_buffer` but has
   no public type page. The rustdoc count therefore includes 448 of these.
2. The [additional entries](generated.txt) cover 56 token client methods,
   27 argument builders, 36 specification functions and 16 `Val` methods. The [treasury](tokens/contract.rt)
   calls the host’s Stellar Asset Contract. The [payload tests](tests/payloads.rs)
   check the encoded field order, multiplexed addresses and signatures.

For every counted method the suite finds the call in both sources, checks
the [resolved receiver in Rust’s intermediate representation](tests/catalog/mir.rs)
and requires a successful paired invocation of that entry point. A changed
SDK inventory, a lost example or an unexercised export fails the run.
This is a method count. It cannot establish which branches, type arguments
or possible transactions will behave identically. Check the
[porting limits](../../compatibility.md) for your use case.

### SDK types and variants

The [type inventory](sdk-types.tsv) pins the declarations of the 54
structs and six enums in the SDK's public Wasm index, including the
15 variant names, payloads and links to their types. The [catalog
check](tests/catalog/sdk_surface/types.rs) reads the same fresh pages
as the associated constant inventory. It excludes raw XDR bindings and
internal pages. A `testutils` type on the guest target fails the check.

The 60 current declarations include 31 data types, 18 environment
services, five utilities and six generated token helpers. The role
describes how the type is used. Some types are local to the guest.
`Error` is a re-export without its own page, and
`BytesBuffer` is reached through `Bytes::to_buffer`.

For 57 types the check selects the first current method for that owner
in the sorted witness table. Three [utility examples](extensions/contract.rt)
are specified by hand. `decode` uses `ConversionError`, `invocation_error`
matches `InvokeError` and `total` uses `UnwrappedIter` via `unwrapped`.
Six deprecated aliases have their own source sites in
[`compat.old_shapes`](compat/contract.rt) and count separately.
Each selected export must pass both host comparisons. Several entries
can share one call. A type example alone cannot establish which
variants or type arguments the comparisons exercise.

The [runtime checks](tests/variants.rs) use the declarations on all six
enum pages to require cases for **15 of 15 variants** across two commands.
Run `SDK_TOOLCHAIN=1.96.0 make test-parity test-conversions`.

| SDK enums | What the paired guests must do |
| --- | --- |
| [AddressPayload](tests/sdkextras.rs) | Split and reconstruct an account and a contract. Check the address kind and all 32 identifier bytes. |
| [InvokeError](tests/extensions.rs) | Preserve a contract code through owned and borrowed conversions. A host abort returns no contract code, even when the number matches a contract error. |
| [Context and InvokerContractAuthEntry](tests/conversion_methods.rs) | Preserve the complete values of all three cases of each enum, including nested calls and constructor arguments. |
| [ContractExecutable and Executable](tests/conversion_methods.rs) | Preserve both executable references and all three address executable kinds. |

For the last two rows the conversion runner reads the discriminator
symbol from each successful guest result, checks the complete payload
against the input and requires all 11 names in both conversion directions
with `Val`. The address and invocation-error checks identify their four
variants by their distinct typed outcomes. These calls exercise the
existing comparison inputs, leave storage alone and require no deployment.
They do not cover every possible payload or combination of nested calls.

### Older SDK contracts

The same locked guest documentation still lists [seven deprecated
methods](legacy.tsv) and [one deprecated macro](legacy-surface.tsv).
The [compatibility contract](compat/contract.rt) exercises them in
isolation. [Its host tests](tests/compat.rs) check the event payload,
log argument evaluation, ledger version, accepted and rejected ranges,
duplicate salts, missing code and a successful replacement on the next
call. The deployment helpers let the test choose arbitrary code. Keep
them in the local host.

The `replay` call emits its original topics and data, followed by the
String topic `"kind"` and Bytes payload `b"kind"`. It has no ledger writes
or caller authorization. [Service arguments](../../soroban.md#constrain-the-arguments-of-a-service-call)
also exercise typed errors, declared events and constructor arguments.
The [diagnostics guest](diagnostics/lib.rs) checks evaluation order with a
named static message and a borrowed slice of words.

The compatibility guest also exercises three aliases hidden from rustdoc.
The `labels` entry exercises `Env::logger(e)` and `String::from_slice(e, "label")`
on a borrowed environment. `labels(29, true)` returns `("label", 30)` even in
release mode, because constructing the log argument increments the local
counter. `labels(29, false)` raises contract error 29. This entry touches
no storage and requires no authorization. `legacy(29, false)` checks the
third alias, `panic_error!`. It raises contract error 29. The success
case returns 29 without touching the ledger. These aliases are separate
from the documented counts.

The same guest checks the hidden `Symbol::short` constructor on
a supplied byte sequence and on prefixes of length zero through ten.
For example `short_code(0x415f3039)` returns `A_09`, while
`short_code(0x412d3039)` traps. It also reads existing state through
`data::Data` and exercises seven older type names in `old_shapes`.
The [source tests](../sdk_syntax/former_names.rs) compare the former
`token::Interface` implementation with the workshop credits guest.
These checks cover source aliases outside the documented method count.

The same guest exercises [generic storage reads](../../soroban.md#modules-traits-and-generic-helpers)
and SDK unwrap traits. `verify_read(39, 7)` removes and replaces a test
key without authorization. `view([true, 7u32], 1)` returns `(7, 8, 2)`
without reading the first value. A missing index, a boolean in the selected
slot or an increment that overflows must fail. This operation only reads
its inputs.

Both runs compare `legacy.tsv` and `legacy-surface.tsv` before replacing
the previous report. Moving an item between the current and deprecated
groups requires a review. An earlier method cannot take the place of
a missing current example.

[Client calls](tests/clients.rs) also check the two public fields of
generated clients. [Schemas](tests/schemas.rs) decodes raw specification
bytes, including nested type paths, errors, events and explicit `Void`.
[Keywords](tests/keywords.rs) supplies an independent symbol map for raw
identifiers. [Presence](tests/presence.rs) compares a missing slot, a
stored `Void` and a failed conversion in collections and storage.

### Named SDK items

A [second inventory](surface.tsv) covers 109 public, nondeprecated SDK
items for the same Wasm target. The [gate](tests/catalog/sdk_surface.rs)
reads two parts of the guest's fresh rustdoc output.

* The module index in `all.html` supplies 97 entries, including 27 traits,
  11 macros, eight attributes, 45 constant paths and six free functions.
  The [XDR guest](xdrparts/contract.rt) exercises each of the 18 re-exported
  integers twice. `limits` uses `xdr::MAX_SIGNERS` and its peers.
  `raw_limits` uses `xdr::r#const::MAX_SIGNERS` and its peers.
* The inherent implementations on the documented SDK type pages supply
  12 associated constants. This scan excludes internal and raw XDR types
  and trait implementations. The [`constants` comparison](tests/xdrparts.rs)
  checks both 256-bit widths and the exact words of all ten `Val` constants.

The [trait check](tests/catalog/sdk_surface/trait_methods.rs) also
extracts every required and provided method declared on those 27 traits.
`trait-methods.tsv` gives a separate successful call for each of the
48 declarations. A single entry point can exercise several methods.
For example, `extensions.record` calls `Event::topics`, while
`extensions.parcel` calls both `Event::publish` and `Event::data`.
The token and asset interfaces each have an implementation and a call for
every member. Marker traits contribute no methods. A declaration and a
particular implementation of a generic trait are separate checks.

The gate checks each mapped syntax site in Rust and the annotated guest
and requires a successful paired invocation in both comparison runs.
For the associated constants and XDR constant paths it derives the
expected spelling from the rustdoc entry and checks it directly in the
named function, including the migrated source. It also compares both
built-in token interface signatures against the locked SDK source.

Open `target/parity/surface.tsv` for the paths, entry points and syntax
sites. Methods, helper calls and generic bounds are traced from the named
entry. Declaration macros and attributes are checked on the module.
An example shows one use of each item. The suite makes no claim about
every trait implementation, macro argument or raw XDR type. Try
[local Wasm imports](files/), [XDR reflection and limbs](xdrparts/contract.rt)
and [trait methods](extensions/contract.rt).

### ABI bytes and payloads

The [spec fixture](tests/specs.rs) compares the entire XDR byte array
returned by each generated method. These raw entries can carry absolute
crate paths. The compiler embeds the locked SDK's arrays independently of
the interface it generates for your contract. The [host test](../host/tests/sdk_specs.rs)
recreates the table from the SDK and checks it byte for byte. To regenerate
it after deliberately changing the dependency, run from the repository root.

```sh
RATTLE_REGENERATE_SDK_SPECS=1 CARGO_TARGET_DIR="$PWD/target/host" \
  cargo +1.96.0 test --locked --manifest-path compiler/tests/host/Cargo.toml --test sdk_specs
```

The [value tests](tests/values.rs) check all 256 low bytes, including reserved
tags, invalid minor fields and error codes. The observer accepts a word
as a number. It never returns a manufactured object handle to the host.
See the [wire value limits](../../soroban.md#inspect-a-wire-value).

## Read the output

After a successful run, open `target/parity/`. The `migrated/` directory
contains the results of the migration pass. A failed run leaves the last
successful reports in place.

| File | Contents |
| --- | --- |
| `invocations.csv` | One row per call, including expected failures. Columns starting with `rust_` and `rattle_` refer to the same inputs. |
| `subcalls.csv` | Signed resource deltas for nested calls, keyed to the invocation and call tree. Parent deltas include all children. |
| `costs.csv` | Recording-mode counters grouped by guest, method, success and charged host cost type. |
| `trait-methods.tsv` | Example and syntax for every method declared on the 27 public traits. |
| `sdk-types.tsv` | Type page, role, witness source, site, export, variants, declaration and type links. |
| `arguments.csv` | Per-method counts for invalid types, lengths and argument counts, reported separately from direct calls. |
| `legacy.tsv` and `legacy-surface.tsv` | One checked call for each deprecated method and macro in the guest documentation. |
| `shapes.csv` | Accepted and rejected simulations after editing fields, lengths and collection elements. Totals include each independent fixture. |
| `sizes.csv` | Wasm byte counts for each guest. Some Rattle modules are larger. |
| `catalog.txt` | Core methods extracted from the installed SDK source. |
| `public.txt` | Every counted rustdoc method and its matching contract entry point, including gaps. |
| `sha256.txt` | Digests of both sets of Wasm files. |
| `pairs.tsv` | Contract names paired with their original and migrated source paths. |
| `proofs/<guest>/` | Proof inputs and queries for the annotated builds. |

### Read resource measurements

[Compare local reports](resources/) with `make resources` after all six
input suites have run. For one suite, use
`python3 -B compiler/tests/parity/resources/report.py --suite pace` after
the command below. The reporter checks fee arithmetic and both CPU meters,
records per-call regressions and can compare against an earlier compiler
build with the same Rust workloads.

Run `SDK_TOOLCHAIN=1.96.0 make test-sdk` for a small local comparison.
Open `examples/pace/out/invocations.csv` and filter on `rank,middle,true`.
Compare `rust_cpu` and `rattle_cpu` on the same row for direct execution.
For the separate simulation totals compare `rust_simulation_cpu` and
`rattle_simulation_cpu`. In `costs.csv`, filter by `meter` first.
The `sdk` and `simulation` cost groups each reconcile to their own totals.
Filter by guest, method, direct outcome, `auth_mode`
and `simulation_success`. Recording a required authorization may allow
simulation to succeed when the corresponding direct call was rejected.
A write in the rejected call's footprint is work attempted by the host.
Check the ledger comparison for committed effects. Keep the four pace
pairings separate when comparing algorithms.

Both guests simulate from their own pre-call ledger snapshots. Before
charging an invocation to a pair, the harness checks the active program
against each input Wasm digest. Eight calls after upgrades run the same
replacement on both sides, four in the local suite and four in Stellar's
examples. The migrated suite repeats the four local calls. They still have to agree on execution, effects,
call trees and budgets. They contribute no measurements to this comparison.
Rows labeled `__check_auth` cover the entire invoking transaction, including
any rejection before the callback begins.

Each `request_sha256` fingerprints the reference host-function XDR, one
byte for the authorization mode (0 records, 1 enforces), then any
supplied authorization entries in order. It is computed outside the
metered hosts. Each `ledger_sha256` fingerprints the pre-call header,
ledger entries and TTLs in canonical key order. The guests must agree
after [normalizing the original program descriptors](tests/main.rs).
Replaying a request against different state is a distinct observation.
The comparison also checks explicit case numbers and reference costs.

The [column definitions](tests/metrics/resources.rs) keep three sources
of information separate, with two additional allocation counters. Each metric has a Rust and a Rattle value.

| Source | Fields | Interpretation |
| --- | --- | --- |
| SDK invocation meter | 12 | Instructions, peak memory bytes, memory and disk read entries, disk bytes read, entries and bytes written, event bytes, and the ledger-bytes and entry bumps for persistent and temporary rent. |
| Host Wasm allocations | 2 | Cumulative linear memory allocated on the direct and simulated paths, counted across VM instances including children. |
| Recording simulation | 11 | CPU and peak memory, read-only and read-write footprint sizes, restored entries, disk read and write bytes, output bytes, authorization entries, events and changed TTLs. Recording may continue past a signature missing from the direct call. |
| Simulation rent | 9 | For code, persistent data and temporary data, compare the number of growing or extended entries, their new rent sizes and [ledger-bytes before pricing](resources/#identify-the-measured-path). |
| SDK fee estimate | 9 | Total and eight components in stroops. The SDK uses a fixed local cost schedule and a conservative rent estimate. It excludes the transaction envelope and inclusion fee. Use fresh RPC simulation and network prices for a transaction. |

The [offline explorer](resources/) and CSV tables show all 43 fields and
two separate diagnostics. `sdk_cpu` and `sdk_memory` measure the test host
through its post-invocation checks on individual ledger entry sizes.
Their cost can vary with Wasm size. Use `cpu` and `memory` for the
invocation itself. The SDK estimates fees before those checks.
For each cost type, compare methods under the same authorization mode
and outcomes in `method_charges.csv`. Use `distribution.csv` for quantiles
of the paired differences. The [fee check](resources/fees.py) recomputes
all nine fields on each side of every row, including the prior run.
You can also [recheck a saved report](resources/#identify-the-measured-path).
A few rent charges can change the total even
when most calls are cheaper.

The [per-cost report](tests/metrics/profile.rs) retains every cost type
charged on either side. It sums CPU, memory charges, iterations and
metered inputs across calls with the same key. The `calls` column repeats
the number of invocations in that group. Never add it across cost types.
A cost with no input-size meter contributes zero to the inputs column.
CPU sums reconcile with `sdk_cpu` and `simulation_cpu` separately. Allocation charges can exceed
peak memory because a host can free memory during the call.

`make test-integers` and `make test-conversions` also write `sizes.csv`
and `costs.csv` next to their indexed `integers.csv` and `conversions.csv`.
The type `u32` has guest name `int_u32`. A row with `converted=false`
is a successful invocation returning a recoverable conversion failure.
Track that distinction when comparing error paths. Constructor setup and
malformed input probes have separate checks. The budgets depend on the
pinned SDK and inputs. They cannot predict latency or other workloads.

For the cost of storing a program, [simulate the initial upload](resources/#simulate-the-first-upload-of-each-module)
from the completed archives. The raw code length, encoded ledger entry,
parsed module memory and upload execution peak all have different meanings.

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
