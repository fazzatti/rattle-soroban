# Rust integer conformance

Use this suite when porting amounts, offsets, time calculations or byte
formats. It tests all twelve primitive Rust integer types, including
`u8`, `i8`, `u16`, `i16`, `usize` and `isize` as local values. These guests
receive `u32` or `i32`, cast before the operation and widen the result
before it crosses the interface. Pointer-sized integers use Wasm's 32-bit
width. The SDK's `I256` and `U256` are separate [host-backed types](../parity/wide/contract.rt).

## Run

From the repository root, follow the [compiler prerequisites](../../README.md#build-the-compiler)
and install the same Stellar CLI 30.1.0 as the [SDK comparisons](../parity/).
Include the Rust documentation component for the inventory.

```sh
rustup toolchain install 1.96.0 --profile minimal --component rust-docs --target wasm32v1-none
SDK_TOOLCHAIN=1.96.0 make test-integers
```

Expect `Matched 1325 integer methods on 53953 calls including 3448 rejections`.
Each of the twelve unmodified guest packages must also build byte-for-byte
through [`build-sdk`](../../README.md#build-an-existing-rust-sdk-project).
The emitted Rattle contract must match that package’s decoded SDK interface.
Everything runs locally. No Stellar identity or RPC service is involved.
Cargo and the prover can need downloads on first use. Reuse a separate
guest build cache by setting `RATTLE_INTEGER_CARGO_TARGET` to its absolute
path. Keep the SDK host cache separate.

For a quick check of the compiler and the final Wasm verifier without
rebuilding Rust guests, use `cargo test --locked --test integer_methods`.
The [primitive regressions](../typed/primitive.rs) include side conditions,
false postconditions and literal parsing diagnostics.

## What counts

1. The [inventory check](inventory.py) reads the inherent implementation
   sections of the installed core documentation for Rust 1.96.0. It compares
   the complete set of safe stable method names for each type against the
   [case table](methods.tsv). There are 109 per type, plus 17 ASCII
   operations on `u8`. Nightly features, unsafe calls and traits are
   outside this count. The ASCII cases include every byte, with original
   and case-bit-flipped second arguments for `eq_ignore_ascii_case`.
2. The [generator](../integer_methods.rs) emits a Rust SDK guest and a
   Rattle guest from the same expressions. Each public Rattle method gets
   a `reads {}` frame. The compiler must prove that frame with Rattle and
   on the final Wasm. The [runner](run.sh) migrates the Rust source
   separately and requires identical Rattle code bytes. Only the Rust
   reference goes through Stellar CLI's optimizing Rust build.
3. The [paired host](../parity/tests/integer_methods.rs) checks the ABI,
   invokes every export and compares full XDR values or errors, ledger
   state and simulation. Boundary cases include the signed minimum with
   `-1`, shift counts over the word size, two-limb carry, sparse high bits
   and zero divisors. The same host CPU, memory and simulation CPU guards
   as the SDK suite apply per invocation. Every method must succeed on
   at least one input.

Open `target/integer-methods/source/i128/contract.rt` beside
`target/integer-methods/source/i128/lib.rs` to inspect a case. The table
uses `T` for the receiver type, `O` for the opposite signedness and `U` for
the corresponding unsigned type. `N` in `BytesN<N>` is the width in bytes.
The third column selects argument names. For example, `abf` adds two
words and a boolean carry. A dash selects a function without arguments.

The output directory also contains migrated source, both sets of Wasm,
SHA-256 values, proof bundles, `cases.tsv` and per-input `integers.csv`.
The index in each CSV row refers to the ordered set returned by `cases`.
A failed run leaves the previous successful set in place.

## Interpretation

The count establishes a working expression per method and type. It does
not cover every Rust calling convention, path or input. For instance,
the generated `from_str_radix` cases use literal strings. The [parsing
guest](../parity/parsing/lib.rs) separately checks dynamic prefixes and
bases. A fixed byte array uses `BytesN` in a contract interface. The frame proves absence
of undeclared effects. For instruction-level arithmetic results and traps
see [the independent compiler proofs](../compiler_proofs/). For business
invariants add [contract rules](../../soroban.md#specifications).
