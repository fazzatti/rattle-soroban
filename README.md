# Rattle Soroban

Rattle Soroban compiles a subset of [Rattle](https://github.com/anthropics/rattle)
to WebAssembly (Wasm) for Stellar smart contracts. Write a function and its
rules in the same `.rt` file. By default, the compiler verifies the rules
before writing the optimized contract.

> [!WARNING]
> **Experimental.** Use this compiler for local development and Stellar Testnet.
> Verification covers the rules you declare under [specific assumptions](compiler/README.md#implementation).
> The compiler itself has not been formally verified.

## Requirements

The examples use **Make** on both supported platforms. Choose one setup.

| Starting point | Requirements | Setup |
| --- | --- | --- |
| Source checkout | Rust and Cargo, Z3 development files and Stellar CLI | [x86-64 Linux](compiler/README.md#linux) · [Apple Silicon macOS](compiler/README.md#macos) |
| Single-file compiler | The executable for your platform on `PATH` | [Check runtime requirements](compiler/README.md#single-file-compiler) |

To [create a single-file compiler](compiler/README.md#create-a-package), run
`make package` on the target platform. Local verification needs no Docker,
background service or Stellar account.

## Quick start

Run these commands from the repository root.

### 1. Build the compiler

Skip this step if you already have the packaged compiler. The first source
build downloads the prover and its libraries (about 925 MB).

```sh
make compiler
```

### 2. Verify a contract

Build the [counter contract](examples/verified-counter/counter.rt) locally.

```sh
make -C examples/verified-counter build
```

The compiler checks the constructor and four methods. A successful build
prints a summary like this one.

```text
All functions verified.
  Proofs   out/proof
  ✓ Built out/counter.wasm (756 bytes)
```

Both paths are relative to `examples/verified-counter/`. The Wasm file is
the compiled contract. Use the files in `out/proof/` to [recheck the Wasm](examples/verified-counter/README.md#recheck-the-wasm).

### 3. Read a verified rule

In [`counter.rt`](examples/verified-counter/counter.rt), `increment` declares
`ensures { result == old(count) + 1 }`. If the stored count is 7, the call
must return 8. A second rule, `ensures { count == result }`, requires the
contract to store that same value.

## Examples

Open the [examples directory](examples/) to try a failing proof or deploy
a contract to Testnet. Each guide includes commands and expected results.

## How a build works

```mermaid
flowchart TD
    parse["Parse .rt source"]
    parse --> plain["Plain Rattle<br/>Keep source"]
    parse --> model["Soroban syntax<br/>Model storage"]
    plain --> rattle["Rattle + AnTT<br/>Numeric proof"]
    model --> rattle
    parse --> emit["Emit Wasm<br/>Link host calls"]
    emit --> optimize["Stellar CLI<br/>Optimize Wasm"]
    optimize --> z3["Z3<br/>Wasm proof"]
    rattle --> gate(["Both checks pass?"])
    z3 --> gate
    gate -->|Yes| write["Write .wasm"]
    gate -->|No| stop["Report failure<br/>Keep prior build"]

    classDef step fill:#f5f7fa,stroke:#8291a6,color:#23354b
    classDef proof fill:#e7efff,stroke:#4766a4,color:#142d5c
    classDef passed fill:#def7ea,stroke:#238657,color:#104b33
    classDef failed fill:#ffe8e7,stroke:#ba4747,color:#742323
    class parse,plain,model,emit,optimize,gate step
    class rattle,z3 proof
    class write passed
    class stop failed
```

**Source verification.** Rattle uses AnTT to prove numeric properties.
It checks [`#[total]` functions](compiler/README.md#rattle-and-soroban-source-files)
directly. For [`#[contract]` methods](compiler/README.md#soroban-effects), the
compiler translates numeric operations and storage updates into a Rattle model.

**Linking and optimization.** The compiler emits Wasm directly. Linking
connects calls such as `storage::set` to functions provided by the Soroban
host. The Stellar CLI then optimizes the module.

**Wasm verification.** The verifier reads the optimized instructions and
uses Z3 to check numeric results, storage access, authorization, events and
traps. If either check fails, the build leaves any previous Wasm in place.

See the [compiler guide](compiler/README.md) for CLI options, language
syntax and verification limits.

## License

[MIT](LICENSE). This project is independent of Anthropic.
