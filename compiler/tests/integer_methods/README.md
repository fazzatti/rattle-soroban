# Rust integer conformance

Use this suite when porting amounts, offsets, time calculations or byte
formats. It tests all twelve primitive Rust integer types, including
`u8`, `i8`, `u16`, `i16`, `usize` and `isize` as local values. These guests
receive `u32` or `i32`, cast before the operation and widen the result
before it crosses the interface. Pointer-sized integers use Wasm's 32-bit
width. The SDK's `I256` and `U256` are separate [host-backed types](../parity/wide/contract.rt).

## Run

After [preparing the compiler](../../README.md#build-the-compiler), run
the following at the repository root.

```sh
cargo test --locked --test integer_methods
```

## What counts

[The test](../integer_methods.rs) reads the [method list](methods.tsv),
constructs Rattle code with and without rules, requires identical emitted
Wasm and checks the verified module against its specification. Each method
and integer type is a distinct case.

## Interpretation

The proof checks purity and the declared rules for the generated code.
For the arithmetic properties of specific emitted instructions, see the
[compiler proofs](../compiler_proofs/).
