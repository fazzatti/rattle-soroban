# Rattle Soroban

Rattle Soroban compiles contracts written in a small Rust dialect of Rattle
(`.rt`) to optimized WebAssembly (Wasm) for Stellar Soroban. You can write
properties alongside a function and use Z3 to check them against the Wasm
that the compiler produces. [Soroban effects](compiler/README.md#soroban-effects)
let you check authorization, storage reads and writes, and event publication.

> [!WARNING]
> **Experimental software.** Use this project for local experiments and
> Stellar Testnet only. A passing proof covers the stated properties of one
> Wasm module under the [verifier's assumptions](compiler/README.md#implementation).
> It does not establish compiler correctness or production safety.

## Requirements

- **Rust and Cargo** with the `wasm32v1-none` target for linking contracts.
  The quick start uses `rustup` to add the target.
- **Stellar CLI** with `stellar contract build --optimize` support. The
  compiler calls it even when you build locally.
- **Native Z3** with its development files and **`pkg-config`**. The compiler
  links to the shared Z3 library, so it must also be available at runtime.

See [compiler setup](compiler/README.md#build-the-compiler) for tested
versions and macOS installation instructions.

## Quick start

From the repository root, build the compiler and verify a contract locally.
This needs no signing key or Testnet account.

```sh
rustup target add wasm32v1-none
stellar --version
pkg-config --modversion z3
cargo build --locked
```

The `ensures` clause below requires the function to return its input for
every `u32` value.

```sh
mkdir -p out
cat > out/identity.rt <<'EOF'
#![dialect(Rust)]

#[contract]
pub fn identity(x: u32) -> u32
    ensures { x == result }
{
    x
}
EOF

./target/debug/rattle-soroban build out/identity.rt
```

Look for `All functions verified.` and the output path `out/identity.wasm`.
Under the verifier's assumptions, Z3 found no input that makes the function
return a different value. Add `--verbose` to see the Wasm hash and solver
details.

**Verification is on by default.** To compile without checking properties,
add `--unverified`. The compiler labels the build and writes it under
`out/unverified/` by default. See [build modes](compiler/README.md#build-modes).

## Examples

Open the [examples directory](examples/) to try local builds, compare proof
failures or deploy and invoke a contract. Check the
[example requirements](examples/README.md#requirements) before using Testnet.

## Compiler guide

See the [CLI reference](compiler/README.md#compiler-cli), learn to
[read verification output](compiler/README.md#read-verification-output)
or write [inline specifications](compiler/README.md#inline-specifications).
Run `cargo test --locked` from the repository root to test the compiler
and examples locally. The tests submit no transactions.

## License

Rattle Soroban is licensed under the [MIT License](LICENSE).
