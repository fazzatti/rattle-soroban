# Independent compiler proofs

Run `make prove-core` from the repository root with the compiler's Rust
toolchain and Z3. This suite uses closed Wasm kernels and scripted imports without
network access or a running Soroban host. It also runs in `make test` and
`make coverage`.

## Private values

The [private value checks](private_values.rs) compare compiled record
projections and boxed enum branches against bit-vector expressions.
The [array checks](arrays.rs) separately prove the import-free path
and the vector-backed path for direct indexing and optional reads.
They redirect the second store to the first slot in each layout and
require the solver to find an input that exposes the wrong result.
The [client checks](clients.rs) model the two invocation imports and
test successful, failed and malformed replies. The interpreter checks
the exact mutable global prefix and import signatures for these
zero-page kernels. Conditional writes retain the old word on an
untaken branch. A changed lane shift and a redirected global write
must each yield a counterexample.

These proofs cover the indicated kernels under their stated import
models. Separate Wasm execution tests cover the indexed scratch reader,
and the SDK host tests check behavior across real ABI boundaries.

## SDK vector search

The [search proof](search.rs) checks the emitted search kernel over arbitrary
argument words, both search outcomes, every 32-bit index and a possible host
trap. It checks the single host request and compares the resulting tagged
index with an independent expression. Shifting the index one bit less must
give a counterexample. The host supplies a search result under its documented
ABI. The proof does not model the host's comparison algorithm.

## ASCII string boundaries

The [boundary proof](boundaries.rs) runs the emitted Wasm for an eight-byte
ASCII literal with a symbolic 64-bit argument. A malformed `u32` must trap.
Valid indices from zero through eight must return true, including the end
of the string. All larger indices must return false. Changing the comparison
to exclude the end must produce a counterexample. This proof covers the
specialized literal. Multibyte strings use the general UTF-8 implementation.

## Checked signed arithmetic

The [signed headroom proof](wide/headroom.rs) compares the compiled
`x <= i128::MAX - y` kernel with a wider mathematical subtraction. In
particular, negative `y` must trap before comparison. The
[tagged arithmetic proof](wide/headroom/tagged.rs) exercises the emitted
early returns for addition, subtraction, six comparisons and headroom.
It marks the continuation so the solver can check exactly when the
full-width operation must run. A change to an overflow predicate must
produce a counterexample.

The [Wasmi matrix](../internal/headroom/tagged.rs) runs the unmodified
module over both signs, the 56-bit payload boundary, cancellation and
the two signed extremes. Independent XDR encoders and decoders supply
the host values. These tests also exercise muxed IDs before and after
address resolution. The solver checks the indicated arithmetic kernels.
It makes no claim about the host implementation or a resource bound.

## Wide SDK values

The [immediate checks](wide/immediates256.rs) compare the emitted
`I256` and `U256` operations with wide mathematical results and check
the arguments sent to the SDK fallback. The [ceiling checks](wide/ceiling.rs)
cover comparison against the maximum signed amount, including failure
order. Negative controls must exhibit a counterexample.

The [scale checks](wide/scale.rs) cover all unsigned 32-bit amounts and
rates for a divisor of 10,000. For arbitrary signed 128-bit amounts they
cover rates 1, 256, 65,536 and 2^31 with a divisor of 256. These are
specific families of inputs.

The [bounded product checks](wide/product_bounded.rs) inspect the emitted
fallback. They check operand routing, propagation of carries and signed
limbs, assuming the input magnitude bounds, successful word decoding
and packing, and the existing upper-half multiplication primitive.
Each low and high pair represents one abstract 128-bit product. The
[range tests](../internal/bounded_product.rs) and [execution tests](../internal/product_words.rs)
check the selection logic and concrete products separately.

## Private SDK conversions

The [guest conversion kernel](user_values.rs) accepts a tagged `u32`,
invokes a private conversion and distinguishes a recoverable error from
a trapping blanket conversion. The reference equation includes all high
payload bits and rejects every noncanonical argument tag. A second module
excludes the value 100. The test asks Z3 to locate the difference, proves
the tagged boundary word is the sole witness and runs that word through
both Wasm modules in Wasmi. This checks the compiled dispatch and boundary
of one concrete policy. Other application policies need their own rules.

## Constructor order and object identity

The [snapshot proofs](vector_extend/snapshots.rs) give the emitted code
arbitrary tagged or malformed words. They check two copies of one local
array and two calls through a shared byte slice. A private function that
only calls `Bytes::from_slice` needs one allocation per call. A separate
two-argument helper retains its materialized input. The host script checks
the bytes or words in guest memory, both handles, lengths, argument order
and each possible first trap. Reversing the final choice must give a
counterexample. A [separate case](vector_extend/slice.rs) keeps an array
returned through a private call on the materialized path.

The local capture pass only rewrites an immutable row with a single
top-level definition and a complete set of recognized constructor or
push reads. It preserves the order of side effects at the original
initializer. An escaping array, a mutable window or a different private
representation can still use host objects. Raw handle numbering in
arbitrary Rust code is outside this proof.

## Contract errors and lifetimes

[Error priority](verification.rs) checks the final instruction stream
under both optimization goals. It uses independent symbolic SDK words for
two inputs, computes the expected tag, first discriminant and success value,
then asks for a disagreement. Swapping two guards must produce a model.

[Keyed TTL](ttl.rs) compares a mandatory request with the corresponding
permission-only program. The emitted bytes must agree. The check separates
a raw storage domain, encoded key and both tagged ledger counts. A different
threshold or reversed arguments must be observable. The deadline cases
exercise inclusive comparison and checked subtraction.

These checks complement the higher-level [contract laws](../../verification.md).
They target the named kernels. The instruction reader does not consume
the contract's proof declarations.

## What the solver checks

Consider a contract method whose body is `a.checked_add(b)` on two `u32`
arguments. The host passes two 64-bit words. Each argument must have
exactly `4` in its low 32 bits. The high halves contain the numbers.

* Malformed inputs must trap before the method returns.
* If the mathematical sum fits, the output must contain that sum and tag.
* Otherwise the method must return the Soroban void word `2` for `None`.
  Ordinary `a + b` traps on that same overflow. `wrapping_add` keeps
  the low 32 bits of the sum.

For kernels built with the [test driver's](../compiler_proofs.rs) `artifact`
helper, the verified and unverified builds must produce identical bytes.
The [range sum tests](range_sum.rs) use unverified output directly to
isolate the emitted arithmetic from the compiler's own induction proof.
A [separate evaluator](wasm.rs) validates and decodes the emitted module.
It consumes Wasm instructions directly, independently of the compiler's
lifting code and contract proof engine.

Every argument is a free 64-bit bit vector. For an actual outcome `A` and
reference outcome `R` the query asks whether this formula is satisfiable.

```text
(A.trap != R.trap) OR (!R.trap AND A.word != R.word)
```

An `UNSAT` result rules out a distinguishing input for that kernel under
the modeled semantics. Timeout, unknown, a counterexample, unsupported
instructions, undeclared imports and unresolved loop bounds fail the test.
For a conditional back edge at the end of a loop the evaluator records
exit states and continues on the remaining path. It must resolve the
condition within 64 symbolic splits.
One negative control replaces an emitted `i64.add` with `i64.sub`. Z3
must find a distinguishing input. The test replays that input on Wasmi
and compares the changed program against Rust's checked addition.

The [scalar pass](../../src/soroban/frontend/constants/immediate.rs)
runs after the source projection. It evaluates small integer computations
on literals and known single assignments, leaves failing operations in
place and skips induction templates. The Wasm verifier checks the original
rules against the reduced instruction stream. The [independent
checks](immediate.rs) use Rust arithmetic and bit-vector formulas in place
of that evaluator. They check the specified kernels, with scripted replies
for the two storage calls. Ledger rollback remains a host property.

## Proof scope

| Component | Checked properties |
| --- | --- |
| Entry and return adapters | Boolean and signed or unsigned 32-bit tags, reserved bits, reinterpretation and optional results |
| [Compact adapters](adapters.rs) | Returning a selected raw word through SDK `Option` and `Result` preserves every bit. Signed and unsigned equality share a body, while their ordering comparisons keep distinct semantics. Wasmi replays a changed local operand, a call redirected to the other comparison and a signed comparison replaced in place by an unsigned one. |
| [Direct conditions](adapters/predicates.rs) | Signed and unsigned equality and ordering at an `if` and a discarded assertion. Check each inverse predicate, Boolean values returned as data, eager operands and skipped branches. Wasmi witnesses distinguish signedness changes and a strict comparison that accepts equality. |
| [Tagged sums and debits](adapters/word.rs) | Separate signed and unsigned 33-bit calculations check the encoded `i32` and `u32` operations on all argument words, including malformed tags, overflow traps and saturation. Switching the overflow comparison to signed ordering yields a replayable witness. The [compiler checks](../internal/tagged.rs) also exercise joins and unknown callers of shared arithmetic. |
| [Successive option checks](adapters/word.rs) | Unwrapping and rewrapping a checked `Option<u32>` still traps on absence. The proof quantifies over the full word. A changed predicate accepts the missing value in Wasmi. |
| [Integer payloads](adapters/word.rs) | A width-32 calculation checks signed and unsigned logic and wrapping operations on register words. Narrow results retain their extension. Wasmi reproduces both signed and unsigned witnesses for XOR changed to OR. |
| [Conditional statements](adapters/statements.rs) | An effect-only `if` preserves the last live assignment. An increment at the maximum traps only on the taken arm. Changing strict order to inclusive order produces a Wasmi witness at equality. |
| [Local copies](adapters/moves.rs) | Immutable copies under both branches, mutation of the source or snapshot, eager divide-by-zero traps and loop-carried state. Changing the selected local yields a replayable counterexample. |
| [Grouped integer checks](adapters/grouped_entry.rs) | Five unsigned arguments and three signed arguments after a boolean. Check every payload, tag and reserved bit. Replacing OR with XOR admits two matching errors. The solver supplies an input replayed in Wasmi. |
| [Paired integer checks](adapters/entry.rs) | Check 48 two-argument exports covering every ordering of i32 and u32. Both low halves must have the complete required tag. The helper may read two equal-tag parameters in reverse order when the body needs the first value next. Canceling two bad tags, delivering the wrong payload or skipping one check must each have a witness that replays in Wasmi. |
| [Repeated constants](adapters/literals.rs) | Four wrapping arithmetic methods mix immediate words and immutable globals. Check the sums, differences and malformed input traps for every 64-bit argument. Redirecting a read or changing the initial value must each give a counterexample replayed on Wasmi. The independent evaluator accepts only unshared immutable i64 globals with literal initializers. |
| [Inlined arithmetic](frames.rs) | Every input word is symbolic. A branch selects either a checked product or a debit while preserving live arguments. Two bounded loops debit a balance, with a final guard for each active loop. Both tagged and unpacked debits must agree with a widened calculation. Four changes to argument, scratch and counter slots and a switch to signed ordering each produce a solver witness replayed on Wasmi. |
| [Conditional scan exits](linear/exits.rs) | Prove the number of separator and adjacent-pair evaluations for every triple of tagged words, including invalid inputs. Reversing either branch must distinguish the emitted module from its mutation in Wasmi. |
| [Physical local slots](adapters/locals.rs) | Disjoint assignments can share one physical slot. Z3 checks both flag values, malformed arguments, a loop back edge and a trapping definition. Reusing the wrong live word has a witness. |
| [Identity adapters](adapters/identities.rs) | An empty conversion can avoid a redundant write. Selecting the wrong argument, moving a snapshot past a mutation or skipping an unused decoder must remain observable. |
| [Host return checks](adapters/host_checks.rs) | A vector read still calls the host once and checks the returned word. Switching the validator from unsigned to signed has two Wasmi witnesses, one accepted only by each build. |
| [Closed scalar expressions](immediate.rs) | The actual folded words at signed and unsigned Rust widths, malformed input tags, mutable assignments, eager overflow and division traps, and the position of two storage calls relative to a failing operation. Wasmi replays a different literal selected by a solver witness. |
| [Private indexed reads](linear/indexed.rs) | The checked read enforces the exact bounds of a dynamic word or byte slice, including an empty range starting inside its allocation. Compound updates preserve an earlier snapshot. A changed index mask admits an out-of-bounds read, which a concrete Wasmi replay confirms. |
| [Writing a slice back](linear/vector/writeback.rs) | Each legal overlap copies from the original row and an invalid offset prevents export. A second proof checks the prefix and suffix calls, exact byte handles and each possible host failure. Redirecting the destination into the original row breaks the first property. |
| [Growing snapshots](linear/growing.rs) | For byte and word vectors, check every edit position, independent observation indices, both sides of the insert or removal, the removed value and out-of-range traps. Observe clones, the emptied source of an append, both ends of a queue and heap ties. Deleting the prefix copy has a Wasmi witness. |
| [Indexed loads](linear/indexed.rs) | An exact constructor justifies a constant byte offset in its immutable array. A shorter slice of that array retains its own bounds. Substituting the first word for the second and weakening a dynamic check each produce a witness. For arbitrary widths, check both directions of chunk traversal, exact remainders, mutable rows and a zero width trap. |
| [Mutable views](linear/inactive.rs) | Front and back chunks, the missing first row of a short prefix and writes through a flattened view keep earlier snapshots intact. A full slice can omit the inactive joins. Its live copy preserves the original array. Removing that copy has a counterexample. Symbolic endpoints and an active division by zero still trap on the specified paths. |
| [Inline expiry requests](adapters/leases.rs) | All six [leases](../parity/leases/contract.rt) exports must preserve the address check, import, tagged counts, raw selector and abort behavior. Changing an inline ledger count or redirecting a same-signature import changes the request even with the same successful return word. |
| [Shared exports](adapters/exports.rs) | Check identical bodies with separate names and specifications, including authorization and the order and class of writes. Redirecting an export or an internal call to another function must give a counterexample. [Relocation tests](../internal/shared_bodies.rs) check direct calls across a LEB128 width change and recover each logical method independently. |
| [Shared vector construction](adapters/vectors.rs) | Two different tuple types call one physical packer. Inspect the two words at the memory address supplied to the host, including on a failed allocation. Reusing the first word changes both requests in Wasmi. |
| [Production host adapters](host_abi.rs) | Every one of the 200 protocol-30 probe exports must match the SDK import, argument order, enabled calls, return word and traps. Wasmi replays counterexamples for an exchanged key and value and a malformed selector tag. |
| Word arithmetic | Signed and unsigned add, subtract, multiply, division, remainder and shifts in ordinary, checked and wrapping forms. Separate width lemmas check extension and range tests. |
| Protocol 30 `Val` | Shallow equality, tag extraction, object classification, shape validity, void and both boolean predicates for every input word |
| [SDK object ordering](sdk_order.rs) | The paired `routing.limit` export preserves the selected `Bytes` handles through `min`, `max` and `clamp`, including ties. Invalid tags, reversed bounds and failed host comparisons must trap. |
| [Runtime symbols](symbols.rs) | Starting at the emitted encoder's byte-object boundary, check every `u32` length, arbitrary bytes, independent host failures and the exact memory slice sent to the host. Up to nine valid digits must produce the word derived from the SDK's small-symbol alphabet. Invalid or longer names take the host path. A shifted lowercase code yields a counterexample. |
| [Dynamic return values](sentinels.rs) | For every 64-bit word, check the SDK serialization of `Some(value)` and `Ok(value)`, plus the exact error word for any `u32` contract code in the presence example. Reintroducing the shorthand guard makes Wasmi trap on `Some(Void)`. The actual SDK contract forwards the word. |
| [Checked range sum](range_sum.rs) | Direct and collected ranges produce identical results and traps for every 64-bit argument, including malformed tags. Wasmi replays a deliberately incorrect addition and compares the real kernel with Rust at the overflow boundary. |
| [Contract error conversions](contract_error.rs) | Owned and borrowed conversions retain the contract category as well as the code. The high contract code is checked as an unsigned value. Accepting a different category with the same code must produce a counterexample. |
| [Storage defaults](ledger.rs) | A lookup precedes allocation of a vector, map, byte object or out-of-range integer literal. An eager default still runs on a valid hit. A malformed value or host failure stops the remaining calls. A [default byte array](ledger/byte_arrays.rs) for `unwrap_or_default` is built only on a miss. |
| [Private record views](record_views.rs) | Two readers share a private loader. Check arbitrary key, map and field words, sorted field names in memory, exact requests, independent host failures, missing entries and inclusive expiry. Successful presence and ledger replies supply a boolean and a `u32`. The sparse unpack script writes two words and treats object handles as opaque. Changing the `i128` object tag to `u128` must yield a counterexample. Wasmi confirms that the mutant accepts a malformed amount even when only the deadline is read. [Separate host tests](../../soroban.md#private-record-views) exercise actual token keys and rollback. |
| [Mixed storage values](ledger/words.rs) | Check a raw write followed by a typed read and the reverse, for arbitrary argument and reply words. A present entry is checked only at the requested read type. Both proofs include the key, storage domain, call order, host failures and missing entry. Checking an `i32` tag in place of a `u32` tag produces a counterexample. |
| [Typed collection reads](lazy_reads.rs) | Vector and map lookups compare all four combinations of checked, unchecked, fallible and trapping reads for `u32`. Check host selection, scratch words, absence, failed decoding and host traps. Positional map checks require both host calls to receive the same selected index, with independent traps and checked replies. Changing either index to zero must produce a distinguishing input even when the host returns the same element. |
| [Tuple decoder](typed_tuple.rs) | For `(Result<u32, PriceError>, bool)` check arity, field order, typed error priority, scratch contents and the returned guest word. A changed second load must produce a counterexample that replays in Wasmi. |
| [Wire guards](typed_reply/guards.rs) | Options and SDK error results over an unrestricted `Val` can forward every word. Typed success payloads and declared codes still need exact checks. Swapping the error branch or changing how mismatches combine produces a counterexample. The tuple case checks the live host requests. |
| [Typed replies](typed_reply.rs) | Decode a `Result<Val, PriceError>` through its SDK word. The code must be declared and the category must be `Contract`. Two mutations accept the wrong category or code. Their counterexamples replay in Wasmi. |
| [Conditional errors](dynamic_error.rs) | Check `demand`, `reject` and `limit` for arbitrary input words. An incorrect code can still trap. Two Wasmi replays detect a changed error word sent to the host even when both versions abort. |
| [SDK errors](error.rs) | Packing each XDR error type and code, preserving arbitrary contract codes, and observing both fields of incoming and locally constructed errors. A mutation that changes `Value` to `Auth` must produce a counterexample that replays in Wasmi. |
| [Local integers and ASCII](narrow.rs) | All input words for 8- and 16-bit signed and unsigned arithmetic, checked and wrapping operations, casts and rotations. The byte predicates, escape positions and case transformations use independent Rust truth tables. [Direct and mutable byte inputs](narrow/ascii.rs) check every discarded bit, reject an off-by-one shift and inspect the decoded module for unnecessary casts. |
| [Word transformations](words.rs) | Comparisons, min and max, bitwise operators, midpoint, absolute distance, rotations, unbounded shifts, reversed bits and bytes, population and endpoint counts |
| Structured control flow | Conditional local updates, early return, clamping, saturating absolute value and short-circuit guards with an observable trap |
| [Narrow integer parsing](control/radix.rs) | For each base from 2 through 36, a transition proof checks that the candidate fits a 32-bit accumulator and detects overflow at the same digit as the quotient and remainder test. Decoded kernels compare representative strings with Rust for arbitrary input words, including malformed base tags. Lowering the accepted magnitude for `-80` in base 16 produces a counterexample replayed in Wasmi. |
| [Private record snapshots](adapters/aggregates.rs) | Reordered fields, an update through a local copy and a discarded division whose zero divisor must still trap. |
| [Three product results](wide/product_tuple.rs) | Compare the emitted signed 64-bit object times two with a 65-bit sum. Model failure at each host call and well-tagged fresh handles on success. A changed clamp direction must disagree. Wasmi compares checked, wrapping and saturating results against Rust for signed and unsigned 64- and 128-bit boundary pairs. |
| [Arithmetic tuples](wide/tuple.rs) | The caller reads each immutable limb once. Inspect both `Option` words and the five-word bitwise and shift result in the vector constructor’s memory. All four 64-bit and 128-bit formats include arbitrary upper count bits, malformed inputs and independent host failures. A changed `None` word or shift mask must have a counterexample. |
| [Clamping](adapters/word.rs) | Narrow sums, differences and products over arbitrary input words. A changed signedness in unsigned subtraction must disagree in Wasmi. [Wide sums and differences](wide.rs) include signed and unsigned saturation. |
| [Byte classification](narrow/ascii.rs) and [character escapes](narrow/escape.rs) | Case equality and escape forms, including invalid tags, character bounds and the hexadecimal alphabet. |
| [Record buffers](protocol/record_buffers.rs) | Sparse and dense field order, malformed values and host failure positions. Equal-layout enum variants still require a recognized tag. |
| [Immediate projections](control.rs) | All twelve integer types parse `"3f"` in radix 16. On arbitrary words, projecting a local result must not suppress its overflow or division traps. Wasmi replays a discarded division mutation. |
| [Temporary vectors](control.rs) | Two range producers with one consuming loop. The endpoint changes between production and consumption. For every word the original range determines the sum, an invalid tag traps, and a fourth item trips the bound. The optimized kernels have no host imports. |
| [Iterator combinations](control.rs) | Sixteen programs with arbitrary inputs. Finite reference tables check filtered zip, extra reads, reverse chain, early take, extrema ties, reverse position, scan, cycle, repeated peek, lexicographic order, flatten and reverse offsets. A separate check compares the length of every half-open `i32` range to a widened difference. The zip kernels require tuple copies to stay in Wasm locals. |
| [Patterns and chains](control.rs) | Overlapping integer guards, repeated attempts, shadowed bindings after failed checked arithmetic, and the final `while let` bound check |
| [Fixed arrays](arrays.rs) | The little-endian byte image passed to the host, call order, handle and index selection, checked update, failed host calls, out-of-range indexing and optional lookup |
| [SDK vector extension](vector_extend.rs) | For two arbitrary input words and every source length, check the input tags, each typed element read, the handle passed to each push, host failures and the trap after the two-item bound. Both operations must be disabled at the final guard. Exchanging source and destination or accepting an arbitrary `Val` must yield a counterexample. |
| [Callbacks and bounded iteration](control.rs) | Optional arguments, residuals, capture updates, eager boolean operators and assignments on every input word pair, eager and lazy traps, a translated contract error, bounded search, labeled exits and iterator limits. Two counted Wasm loops check the last permitted guard, early breaks and continues against independent reference results. |
| [Wide words](wide.rs) | Signed and unsigned 64- and 128-bit add, subtract and bit operations. Selection of immediate or object encodings, host guards, argument order and failure. |
| [Empty SDK objects](protocol/empty.rs) | Prove the tagged zero address, zero length, distinct return channels and abort order when empty and nonempty constructors share an import. Check standalone and explicit constructors separately. Changing a zero length to one must produce a witness replayed by Wasmi. |
| [Sign tests](wide/order.rs) | For an arbitrary signed 64- or 128-bit argument word, check each comparison with zero using a dedicated or shared decoder or an existing host comparator. The host may reject an object access. |
| [Wide comparisons](wide/order.rs) | For signed and unsigned 64- and 128-bit operands, compare the emitted code for the six relations, min and max with whole integers. Check the original handles on ties, tag traps, order and failure of every live accessor. A signed comparison of the low words must admit a counterexample. |
| [Unsigned carry and borrow](wide/carry/sum.rs) | One extra bit models the exact sum or difference from 8 through 128 bits, including `usize`. Arbitrary argument words cover malformed tags and Boolean inputs. For 64 and 128 bits the checks include each field, destructuring with discards, host accessor order, allocation, vector contents and possible host failures. Flipping equality at either limb loses the flag or changes the low word when the second operand is `MAX` and the bit is set. |
| [Unsigned carrying products](wide/carry.rs) | A base-2^32 split for the upper product, both unsigned carries, and the balance across one or two rows of 64-bit digits. The unsigned 128-bit immediate test has a separate equivalence check against the bound 2^56 before its application to an arbitrary product. The instruction checks cover 8 through 128 bits, `usize`, pair returns, destructuring and host encoding. [Wasmi replays](wide/carry/replay.rs) compare Rust boundary values and detect a wrong shift and a wrong carry comparison at both wide widths. |
| [Midpoints and distances](wide/distances.rs) | Compare both widths and signs with exact sums or differences using one extra bit. Check the sign of a negative odd sum, unsigned distance up to the full unsigned maximum, input validation, output encoding and host failures. |
| [Rotations](wide/rotate.rs) | Compare both directions on arbitrary 64- and 128-bit integers and every 32-bit count with the solver's bit-vector rotations. A changed bit test must produce a counterexample for the 64-bit half exchange. |
| [Wide square roots](wide/root.rs) | Check the actual Newton loop's seed, branch and assignment, host observations and the operands of the extra digit. [Arithmetic lemmas](wide/root/math.rs) establish the invariant and unscaling. Replay changed seed and borrow instructions beside Rust boundary samples. |
| [Wide integer logarithms](wide/division/log.rs) | A quotient bound for every upper product and a separate carry condition. Wasmi checks signed and unsigned powers and their neighbors against Rust. A zeroed bound undercounts a power above 64 bits. |
| [Fixed-base logarithms](wide/logarithm.rs) | Compare the emitted binary and decimal logarithms, both checked and trapping, against intervals between exact powers for signed and unsigned 8–128-bit inputs. Wide decimal proofs split on the highest set bit and retain all lower bits, malformed words and host failure paths. Wasmi replays a changed low-limb comparison at 10³⁸ and checks Rust powers and their neighbors. |
| [Primitive 128-bit division](wide/division.rs) | All input words, tags, limb order, host failure paths, checked and trapping guards, result signs and final packing. The [round proof](wide/division/round.rs) checks a single emitted iteration and separate induction lemmas. [Wasmi](wide/division/replay.rs) exercises Rust boundary cases and mutations. |
| [Specialization](specialization.rs) | Two modules with the same helper name, signed and unsigned comparisons, distinct const arguments and a trait default calling an override, macro binding scopes and writes that precede an early return in a mutable method. Private trait dispatch, a concrete associated type, a named optional mutable borrow, explicit enum discriminants and a payload read guarded by its live variant. |
| [Counted loops](counters.rs) | The emitted loop shape for every compact bound from 2 to 64. For an arbitrary remaining count and guard, Z3 checks the final trap, exit, counter update and decreasing rank with both unit and byte strides. A double increment must fail the induction step. |
| [Fixed-array counts](linear.rs) | Signed and unsigned comparisons of array items with a symbolic threshold. The expected count sums independent bit-vector comparisons. |
| [Fixed UTF-8 fields](linear/utf8.rs) | Rust supplies all 256 single-byte results and all 65,536 mutable two-byte results, including ASCII edits and untouched invalid input. Symbolic checks compare diagnostics for shared and mutable owners, ordered evaluation and the contents of valid fields. Wasmi distinguishes `F4 90` from an incomplete sequence when a continuation bound changes, and checks untouched neighbors of shorter mutable windows. |
| [Unicode and byte windows](linear.rs) | Scalar validity, UTF-8 and UTF-16 widths, digit conversion, both surrogate halves and preserved bytes after an encoding. All input words to a two-byte UTF-8 validator and decoder, and all eight valid width partitions of a four-byte input. The [four-byte diagnostic check](linear/utf8.rs) independently finds the longest complete prefix, distinguishes truncation from the first malformed sequence and catches a relaxed continuation limit. The larger [Unicode tables](../unicode/) have separate exhaustive comparisons. |
| [Selected byte arrays](lazy_reads/byte_words.rs) | For every pair of vector and index words, check the bounds request and the selected read. Only a live byte object gets a length request. A successful probe reuses that exact word. Check the ordinary trap and both recoverable errors. Changing the width from four to five must distinguish both methods. |
| [Byte arrays on the ledger](ledger/byte_arrays.rs) | Check the key, domain and stored word, the exact width on a hit and the final write of `try_update`. A stored `Void` must be a hit with no length request. Mutate the width and the sentinel separately and require a witness for each. |
| [Ledger adapters](ledger.rs) | Authentication before writes, conditional deletion, fallback reads, validation of the returned word, persistence domain selection and the distinct presence flag for a stored `Void`. A mutation that clears the flag must yield a counterexample. |
| [Mixed SDK keys](ledger/mixed.rs) | Two exports of the complete records guest check instance and temporary storage requests, raw and typed key aliasing, the literal bytes of a string key, the slice bounds of a byte key and the tuple returned after the reads. A retargeted write must change the return value in Wasmi. |
| [Cross-contract calls](clients.rs) | The two client guests and six generated kernels exercise call targets, symbols, ordered argument words, authorization requests before writes, typed replies, unknown errors, aliases and the guard on a follow-up call. Each modeled host call can fail independently. Swapping the quantity and cap must yield a counterexample that replays in Wasmi. |
| [TTL extension](ttl.rs) | Temporary and persistent keys, current and specified contracts, instance and code selection, threshold and limit argument order, and failure propagation. Exchanging the two ledger counts in an emitted call must yield a counterexample. |
| [Contract events](events.rs) | The event guest's `fill`, `page` and `reset` exports check the authorized seller, borrowed fields, all thirteen ordered topics on a page, overflow and unit data. A repeated order ID must produce a counterexample. |
| [Event data](protocol/eventmaps.rs) | The other three exports check both forms of map construction, exact key bytes and value order, the omission of `Void` from sparse data, a long topic name and a topic-only event with a `Void` payload. |
| [Nested authorization](protocol/nested.rs) | The guest must authorize the exact target, function, owner and approved amount before calling the bridge with the requested amount. The call must return `Void` or trap. |
| [Contract lifecycle](protocol/factory.rs) | All fourteen factory exports check code hashes, salts, addresses, constructor arguments, executable variants, reference keys, storage selectors, lifetime requests and returned values. A separate case uses different deployer and executable owner inputs. |
| Integer square root | The decoded `u32` loop implements sixteen descending candidate tests. Alignment and an inductive interval proof establish the floor property. |

[Additional control checks](control.rs) exercise forward and backward
consumption at a single remaining endpoint, and an adjusted item retained
after a rejected peek. The [local value checks](specialization.rs) inspect
the emitted boxed word and its position. [Storage presence](ledger.rs)
checks the imported call sequence and the two words read back from the
returned pair. These properties apply to the selected generated code and
the declared host responses. Actual ledger behavior is checked separately
in the [SDK host comparison](../parity/tests/presence.rs).

For the square root, let `r` be the selected prefix before testing bit
`m`. The invariant is `r² ≤ n < (r + 2m)²`. Initially `r = 0` and
`m = 32768` for every `u32` input. The next candidate is `r + m`. Its
square fits in 64 bits. Select it if its square is at most `n`. Either
choice leaves `r² ≤ n < (r + m)²`, which feeds the next half-width step.
After the last step the upper bound is `(r + 1)²`. This decomposition
avoids asking Z3 to solve a single deeply nested nonlinear formula.

The [tuple kernel](typed_tuple.rs) accepts symbolic input and field words,
vector length and independent host failure choices. It checks the actual
`vec_unpack_to_linear_memory` destination and count, each loaded word,
the new vector contents and the error lookup. A non-vector can be a
recoverable conversion failure. Wrong arity aborts the unpack. A malformed
field terminates conversion before the next field. A second load from the
first slot instead of the next is rejected by Z3 and reproduced in Wasmi.
The obligation ends at the guest's return word. Transaction rollback on
an error return is checked separately by the SDK host.

The [SDK error checks](error.rs) cover all 100 pairs of protocol-30
`ScErrorType` and `ScErrorCode` discriminants. The two branches of each
kernel construct different errors using `from_type_and_code` and
`from_scerror`. Both `ScError::Contract` and `from_contract_error` accept
the full `u32` range. The SDK's `Error` wrapper checks the low byte for
tag 3. Its predicates compare a 24-bit type and a 32-bit code, including
for payloads outside the XDR enums. These checks end at the Wasm return
word. The host's interpretation of an error return is a separate step.

A further 118 checks exercise the public conversion forms on decoded
Wasm. They cover owned and borrowed contract errors with arbitrary codes,
the seven supported codec error cases and all 100 pairs selected through
the static variant tables. The expected words use the SDK discriminants.
These checks require no ledger or host error interpretation.

The wide-word checks treat every input as a potential immediate, object
or malformed word. A valid immediate carries 56 bits. For an object, the
host may trap or return an arbitrary limb on each read. Each proof computes
the mathematical sum or difference using one extra bit. It checks that
the compiled program selects the right trap, `None`, immediate or object
constructor and passes the right limbs. A mutated constructor with the
high and low limbs exchanged must admit a counterexample. These checks do
not require assumptions about object handles being numerically ordered.

An [immediate and copy check](immediate.rs) exercises a snapshot across
a bounded back edge. A copy from an unchanged local can disappear.
A later write to the source must leave earlier snapshots intact, even
on the final guard. The solver also checks a changed local operand.
Run `cargo test --locked --test compiler_proofs -- control::immediate:: adapters::`
to include these checks and the local slot and host return cases.

The array kernels use one zeroed page. The evaluator models
`i64.load`, `i64.load8_u`, `i64.store` and `memory.copy` with a symbolic array of
bytes, little-endian words, explicit bounds and snapshots. A copy reads
the original range even if it overlaps the destination. The solver
must prove that every live variable-size copy in these kernels fits
the 32-byte expansion. Fixed copies of up to 256 bytes expand directly.

When a loop has a [constant allocation stride](../../src/soroban/backend/linear/cycles.rs),
the counter starts at `−limit × stride` and increases by `stride` after a
completed body. A final native comparison supplies the Wasm condition
directly. Other guards use `i64.eqz` followed by `i32.eqz`. A false
guard skips the entire `if`.
For a true guard the exhaustion check precedes all body effects. Only
a continuing body reaches `br 1`, which returns to the loop header.
The evaluator saves the locals on exit paths and rejects a 65th live
back edge in a single execution of this loop. In the
[negative control](counters.rs), two `nop` instructions replace `br 1`.
The changed code returns after one body. On a request for four trips
the original traps at the final guard after the third body.
The interval proof assumes each planned slot fits and checks the emitted
address equation against the expanded form. One kernel with two-word
snapshots checks three bodies and four guards for arbitrary inputs.
The proof checks malformed words and exhausted bounds together, then
each possible trip count. For repeated additions the independent
[interpreter](wasm.rs) checks the low half of the right operand.
A separate bit-vector proof establishes that when this half is zero,
the sum keeps the low half of the left operand and adds the high
halves modulo 2³². This holds even if the left operand has an invalid tag.
Replacing the address displacement with a fixed slot corrupts the first
snapshot on a later write. Wasmi must reproduce the solver's witness.

The [array tally](linear.rs) checks a mixed method. The script verifies
the two input words in memory at construction, the SDK unpack address
and length, each unpacked word, and the position of the ledger read.
Failed imports must stop the script at the first failed request.

The [private buffer kernels](linear.rs) need no host. They cover
arbitrary word arguments, checked and trapping ranges, sliding windows,
disjoint borrows, copies made before mutation, both ASCII case conversions
and a prefix reversal. The reversal checks each valid length separately
and proves that every other width or tag traps. Changing the byte stride
of a word load from eight to four must have a counterexample.

[Private array reads](linear/fixed.rs) can reuse a saved scalar up to
the next write to the scalar or the row. The proof reads from both
branches before mutating the row, then checks the new value. A changed
local number has a witness replayed in Wasmi. For a [split callback](linear/tuples.rs),
the head and tail length feed the two bindings directly. The prefix
bounds still trap and a store that aliases two elements changes the result.

The [fixed-array checks](linear/fixed.rs) exercise a generic helper
reading an immutable caller snapshot, a private sort and an optional
nonzero input. Deliberately overlapping the two allocations gives a
Z3 witness that replays in Wasmi. For a literal index inside the known
extent, the physical load uses the low address and a constant byte
offset. A separate query proves that the last byte is within the reserved
interval, including after relocation. Changing an aligned load from the
second element to the first must change the result for a concrete input.
A dynamic index still needs the checked path. [Partition point](arrays.rs) has
separate checks for a private array and an ordered host script. Both
must give the same result on repeated keys.

The [window proofs](linear/writebacks.rs) check the Wasm for five
two-element updates with arbitrary argument words, including malformed
tags, out-of-range endpoints, empty slices and a zero chunk width.
Deleting the final suffix copy must yield both a solver witness and a
different Wasmi result. A separate argument covers arbitrary endpoints
and aligned descriptors up to the one-page allocation limit. It checks
the packed addition, inclusive bounds, capacity and preserved length for
equal-width replacements. Replay restores both conditional expressions
and rejects a different destination, displacement, call or operand list.

The [private snapshot checks](linear/views.rs) cover an indexed update
without a slice, hit versus insertion at index zero, and the status and
both words after two disjoint writes, including failure. An incoming
`BytesN<4>` must still make the exact three host requests to check the
length, write a byte and check the returned length. A separate Wasmi
test inspects the compacted bytes from a local array at every position
and replacement byte for length 12. It exercises failed allocation,
bad result tags and two mutations. This bounded replay covers that length.

Further kernels prove the first field length in forward, reverse and
inclusive splitting and the first equal run. For every field index a
trailing empty field must survive and match offsets must use non-overlapping
occurrences. Changing `split` to `split_terminator` must distinguish
index 2 in the fixture. Selection is checked against
a min/max expression for the median and maximum of three unsigned values
and both possible ranks of a pair, including the result of a write.
For three independent symbolic indices the disjoint access check must
return the first bounds or overlap error. Other claims distinguish closed
and half-open intervals and verify that two writes affect only their
designated positions. A separate group proves prefix lengths, inclusive
and exclusive cuts, first and last elements after a cut and unchanged
lengths after an invalid request. Four claims check a pair of detached
mutable references and both untouched neighbors of their parent slice.

More checks cover scratch initialization, identity inside a subrange
of equal values and wrapping byte positions. Separate byte kernels check
two-byte UTF-8 prefixes and ASCII escaping. For 8-, 16- and 32-bit
integers, a byte-addressed model checks private reads and writes for
both signednesses, byte orders and invalid indices. The properties
refer to the generated Wasm. They assume neither an allocator nor a
successful host call.

For [private pairs](linear/tuples.rs), the tested branch constructs
two scalars and immediately unpacks them. The independent checks follow
the selected branch, both field positions, the empty input and the two
insertion cases of a binary search. A nested selection reads the last live
word of a one- or two-element prefix. An empty prefix returns a wrapping
difference without reading an element. The checks keep invalid tags and lengths
in the domain. A changed byte offset must produce a witness that also
replays in Wasmi. The [layout rule](../../src/soroban/backend/linear/tuples.rs)
applies to an isolated export whose pair has no other use. An exported
tuple still uses the SDK vector encoding.

The [bounded search checks](linear/search.rs) compare a partition of a
six-element prefix containing duplicate keys with a linear count. They
also check the wrapped callback count for every initial counter value.
A four-element signed-key scan must stop at the first inversion. Both
kernels cover arbitrary input words, invalid tags and excessive lengths.
Shortening the private loop count must yield a witness that traps on
Wasmi while the original returns the expected result. Changing just the
loop's inclusive comparison to strict moves the boundary from four to
one with the final probe and callback count intact. Run
`cargo test --locked --test compiler_proofs -- linear::search::`.

For [host vectors](arrays.rs), the evaluator snapshots memory at calls.
The proof requires the vector constructor to receive the exact two
argument words in order. For a valid index it assumes a successful host
read returns the selected value. After a successful write the next read
returns the updated value at that index or the original value elsewhere.
Host failures are independent symbolic inputs. An overlapping-store
mutation must have a counterexample. Host writes into guest memory are
outside these kernels.

The [evaluator](wasm.rs) starts with one zeroed page, then copies
constant active data segments in order. Later segments can overwrite
earlier bytes. A comparison against Wasmi checks that rule at the end
of the page and rejects offsets that prevent the module from starting.
Passive segments, dynamic offsets and extra pages are unsupported.

The [vector exit checks](linear/vector.rs) inspect both the pointer and
the words passed to the SDK. A single visible sort can finish with just
one vector constructor. A tuple exit passes the resulting SDK handle and
the exact comparison count to a second constructor. Both imports can fail.
A changed length has a witness in Wasmi. Run
`cargo test --locked --test compiler_proofs -- linear::vector:: arrays::sort arrays::signed`.

The [sorting checks](arrays.rs) inspect a final vector constructor on
two paths. The first uses a single aligned private range, with no host
lookups before the final import. The fallback calls a private function
that returns an SDK vector. Its script checks every intermediate read,
including the original handle, index, and trap position. Both paths
read back the entire vector at the final import. They
prove nondecreasing order for five unsigned words, nonincreasing order for
three signed words and unchanged multiplicity for any symbolic word.
Replacing any one of the ten unsigned comparisons by a signed one
must produce a counterexample on each path. Two search checks compare
`partition_point` with a
linear count over `[1, 3, 3, 7]` for every key and both strict and
inclusive predicates. They also check the handle and index at each probe.

For primitive 128-bit division the evaluator checks the initial limbs,
counter and result paths independently of each transition. When the
divisor magnitude is below `2^63` and a high remainder is nonzero,
[variable-width digits](wide/division/digits.rs) use the leading zeros of
the current remainder. The tests inspect the emitted division and
remainder operands, prefix decomposition, quotient width, unread suffix
and strict counter progress. The arithmetic argument uses the laws of
unsigned Wasm division. A signed shift mutation must change execution
in Wasmi.

For larger divisors a separate check runs the emitted normalization
step with arbitrary high remainders and low dividend words.
Every bit skipped must contribute zero to the quotient. The saved prefix
is strictly smaller than the divisor, the remaining suffix retains the
correct bits and the count lies between 1 and 64. A sign-extending shift
changes the remainder in a Wasmi replay. The repeated transition consumes one
dividend bit, conditionally subtracts the divisor, propagates the borrow
and branches on the remaining count. A separate integer proof preserves
`prefix = quotient × divisor + remainder` with `0 ≤ remainder < divisor`.
The proof uses Wasm's unsigned 64-bit division and remainder semantics.
It does not model meter exhaustion. Mutating the equality test, borrow,
checked guard or initial count must fail a check.

The [mutable borrow proofs](borrows.rs) quantify over all input words,
including malformed option tags. They compare the taken and retained values
of `take_if` after a wrapping increment, eager and lazy insertion under
overflow, and equivalent updates through eight local reference forms.
Separate claims check both owners and both returned words after a reborrow,
swap, replacement and take. Changing the emitted threshold test to reject
equality must produce a counterexample. Two tuple kernels check both
fields after a conditional swap and simultaneous reassignment. The
evaluator rejects any host import in those kernels. Scalar replacement
is limited to locals whose writes construct a tuple and whose reads
project individual fields.

The [directory transfer](../parity/directory/contract.rt) uses two
nested borrowed helpers. The proof checks both final balances and the
success flag in memory, including insufficient funds, overflow, input
rejection and host failure. Two capture kernels check that sequential
closure calls share an updated counter and leave the outer binding alone.
Passing a copyable `move` closure through `impl FnOnce` snapshots its
counter. Forwarding a borrowed callback through two generic helpers
preserves the shared counter. The two results differ by one on every
valid `u32` input, with wrapping addition.

The [symbol checks](ordering.rs) compare all pairs of six-bit codes
with an independent ASCII table and check the effect of the first unequal
digit. The weights permute the nonzero codes and preserve zero.
Equality and inequality can therefore compare the packed sequences of
nonzero digits without calculating the weights. All four tested operators
(`<`, `>=`, `==`, `!=`) must agree with the reference on short symbols
or issue the right host comparison when a symbol is an object. The
checks include invalid tags and host failure. Changing the ordering
weight of `_` or masking out one bit of an equality operand must produce
a distinguishing input.

The [object ordering proof](sdk_order.rs) uses the full
[routing guest](../parity/routing/contract.rt). It gives the three
`Bytes` inputs arbitrary 64-bit words. The host compares byte contents
according to a total preorder. Two bits of rank per input suffice for
all possible orders and ties. Identical handles have equal ranks, and
different handles can have equal ranks. The proof checks the operands
and guards of all five comparisons, the four tuple words in memory,
and the returned vector handle. Any host request can fail independently.
It assumes consistent comparisons and leaves the host's byte storage
and comparison algorithm outside the model.

For equal contents, Rust `min` keeps its first argument, `max` keeps
its second, and `clamp` keeps the receiver. Wasmi replays two mutations
that reverse the respective tie choices. Each must change the selected
handle and its identity flags for three distinct handles holding equal
bytes, while preserving strictly ordered cases. The
[paired tests](../parity/tests/routing.rs) also compare the two guests
with real SDK byte objects.

The [runtime symbol proof](symbols.rs) also starts at the public
[`approval_tag` export](../parity/extensions/contract.rt) in the full guest.
For every 64-bit argument, only the two Boolean words can reach the first
host request. With `false`, a successful call must pack the SDK's immediate
encoding of `authorize` and the Boolean word zero into the returned tuple.
With `true`, the guest must copy all ten bytes of `-authorize` to the
constructor's input buffer. The proof checks the bytes at both host
boundaries, the copy length, the buffer address and every request guard.
It allows each host operation to fail independently. It even checks the
tuple if the constructor were to return an object. The
[host tests](../parity/tests/extensions.rs) require the actual rejection
with `Value/InvalidInput`. Reversing the compiled branch must yield a Z3
witness. Wasmi replays it against both versions with a scripted rejection
and checks which one reaches tuple construction.

The [host adapter proof](host_abi.rs) takes the same unverified Wasm
probe as the [host tests](../host/tests/protocol.rs). The
[SDK macro](../support/catalog.rs) supplies the production module names,
fields, argument types and result types. The proof checks the complete
export set and links each import by name and arity. Each of 200 queries
ranges over all argument words, including invalid tags. A failed entry
check must prevent every host call. `Val` arguments accept arbitrary
words, including the probe's representation of `ExecutableTagObject`.
The host validates object identity, selector values and payloads beyond
the guest's tag checks.

For each helper and target call, the model allows an independent trap
or any 64-bit reply. It checks conversion between small integers and
object limbs, signed and unsigned return wrapping, storage and TTL
selectors, inline symbol lengths and plain addresses passed as muxed
addresses. The probe forwards memory offsets and lengths without accessing
the buffers. A memory access rejects the forwarding proof. Other probes
that read memory require explicit buffer contents. Each export also needs a satisfiable path through all its
calls under this model. A successful symbolic reply to `fail_with_error`
is permitted for this forwarding check even though the real host aborts
the call. The proofs cover guest behavior at the import boundary. Host
memory effects, ledger changes and the operations themselves remain opaque.

The ledger tests declare the permitted protocol-30 imports by module, field
and arity. For every static call site the evaluator records the path on
which it runs and its raw operands. The specification compares the order,
guard and arguments, including attempts that fail. A host call may trap
or return a scripted value. `has` returns a boolean and `get` may return
any word. The write and authorization calls acknowledge with void. Failure
of authorization must prevent a later write. A second negative control
changes the emitted persistent storage selector to temporary. The query
must find an input where that changes the request. The host executes no
real transactions during these proofs. The [paired tests](../parity/)
separately check authorization and rollback in an actual SDK host.

In [`records.replace`](../parity/records/contract.rt) the first write stores
`1u32` under a typed `u32` key. The second stores `n` under an arbitrary
64-bit `Val`. Both typed inputs must pass their tag and reserved-bit
checks before the first write. The request proof gives every call an
independent failure flag, lets `has` answer either way and lets `get`
return any word. It checks the arguments even on a failing call.

A second proof derives successful lookup replies from the **emitted**
writes, starting with an arbitrary old value and presence flag. An inline
`u32` key has a unique representation, so the result is `n`
when the raw key matches the whole word, and `1u32` otherwise. This
comparison applies to a lookup at a typed `u32` key. Object equality and
the validity of opaque handles remain host responsibilities. A mutation
redirects the second write to the typed key. Z3 supplies a signed key
with the same high bits as the unsigned key. Wasmi executes both guests
against separate fresh stores and checks the calls and different returns.
A second witness sets `n` to one. The changed write must still be visible
in the trace even though both programs return one.

For `records.label_keys` the proof follows all twelve host calls through
the temporary writes, lookups and tuple construction. It checks the
bytes `Code` at the supplied pointer, the full `0..4` byte slice and both
words in the output buffer. One query allows arbitrary lookup answers.
The other assumes equal strings retrieve the stored number and the
whole byte slice retrieves `7u32`, even if the host allocates new handles.
Changing `Code` to `code` must be detectable even when the constructor
aborts before either write. The [host comparisons](../parity/tests/records.rs)
exercise the two key types with identical and different byte sequences.

The [TTL tests](ttl.rs) check 16 kernels against the protocol-30 imports.
All input words and each host failure are free. Successful reads return
a tagged address or ledger sequence with an arbitrary 32-bit payload.
A malformed argument must trap before any request. A failed persistent
extension must prevent the following temporary extension. The deadline
kernel compares a 33-bit sum of the ledger sequence and caller threshold
to the deadline, independently checking the emitted subtraction, underflow
trap and inclusive guard. These proofs cover the request and return path.
The [Stellar TTL tests](../parity/tests/stellar/ttl.rs) separately observe
ledger lifetimes in a Soroban host. Rent and archival policy are outside
the symbolic model.

In the [event guest](../parity/eventmaps/contract.rt), both `automatic`
and `dense` build the published map separately from the map returned by
`Event::data`. The first path must supply the sorted keys `id`, `note`
and `tag` with their corresponding values to the correct host import.
The host interprets the sparse constructor. The second path calls
`map_put` in declaration order. The [proof](protocol/eventmaps.rs)
checks that only a sparse map skips writes of the exact `Void` word.
Both paths retain `false` and `Some(0)`. The `beat` export must publish
the `heartbeat` topic and ID with a `Void` payload. The [SDK tests](../parity/tests/eventmaps.rs)
compare the resulting events and returned maps in real hosts.

The [nested authorization test](protocol/nested.rs) follows all eleven
host requests in [`nested.run`](../parity/nested/contract.rt). It reads
the two record constructors' field names through their pointer and length
tables. It also checks each corresponding value and every vector element
in guest memory at the instant of the request. This matters because later
requests reuse the buffer. `allowed` and `actual` are independent inputs.
Only the first belongs in the authorization. The bridge receives the
second. Whether a matching authorization exists is up to the host.
The [host tests](../parity/tests/nested.rs) check the successful write
and the refusal to write after an amount change.

For the [factory](../parity/factory/contract.rt), each `BytesN<32>`
check must validate both the object tag and the length response. A valid
salt can trigger a length request before the compiler checks the hash.
The `info` proof allows independent presence replies and requires a
successful path for both a present and a missing hash. The other
[factory tests](protocol/factory.rs) check the exact arguments to
deployment, replacement and executable reference operations. For
`bootstrap`, the constructor vector must contain exactly the supplied
administrator. For `create_many`, the deployment request must forward
the supplied vector handle. The proof leaves its contents opaque.

For `bind`, the guest creates a reference map and immediately reads its
owner and tag. The proof checks the exact keys and values submitted to
the host, proves that both fallback lookups are unreachable and requires
the original words in the deployment and tag requests. Replacing the
cached owner load with the adjacent tag load yields a counterexample.

`install` and `upgrade` check the executable vector shape and the
`ExternalRef` and `Wasm` names in guest memory. The host supplies a
tagged `u32` length and can reject the symbol lookup. The returned
index is otherwise unconstrained. Both exports must have successful
paths for external references and for both inline and object encodings
of `Wasm`. The proof assumes the vector retains its variant on reread
and the host compares the two variant names correctly. Each successful
map unpack writes two independent raw words to the requested static
destination. The proof checks the `owner` and `tag` names, field tags,
repacked values and subsequent requests. Object handles can change on
reread. These checks pin the emitted guest's request order. The Rust SDK
can allocate a constructor vector later, after creating the tag. The
[paired host tests](../parity/tests/factory.rs) exercise actual deployment,
address derivation, duplicate salts, ledger lifetime and code replacement.

These three suites use the same [request checks](protocol.rs). Successful
allocations return opaque tagged handles. Every host request can fail
independently. The proofs compare every enabled request, including one
that traps, and require a feasible successful execution. Six changes to
emitted bytes must yield counterexamples that replay in Wasmi against
both versions. They drop a `false` entry,
exchange two published fields, substitute the requested amount for the
approved amount, change a field name in a data segment, exchange the
validated salt and code hash or pass an address in place of its
constructor vector. Two additional solver checks read the wrong unpacked
field or discard a vector update at a block exit. Each change must break
a successful external upgrade while preserving the Wasm path.

The [pace application](../../../examples/pace/) combines the ABI, ledger and
memory checks on [all three exports](pace.rs). For five arbitrary words,
`middle` must reject invalid tags or produce a correctly tagged number
with at most two times strictly above it and at most two strictly below.
The `record` proof uses this separately checked median and compares every
enabled host call. It checks rejected batches, invalid state, successful
and failed authorization, a strictly better saved value, the two exact
event topic words in memory and the event data. Any of the six host calls
can fail. A mutation from `i64.ge_u` to `i64.gt_u` must admit a counterexample.
The `best` proof checks a missing, malformed or present old record. The
proof assumes boolean existence replies and uses an arbitrary opaque vector
handle for the topic list. It does not assume host rollback.

These are universal claims about the named emitted kernels. They rely on
the reference specifications, the independent instruction semantics,
Wasm validation, the Rust test harness and Z3. They do not establish
compiler correctness for arbitrary source, Soroban host behavior,
all optimizing transformations, resource costs or cryptographic properties.
[Contract proof obligations](../../soroban.md#proof-boundaries) and
[host comparisons](../parity/) check different properties.
