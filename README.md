<div align="center">
  <img src="editor/assets/icon.png" width="128" height="128" alt="R with a check mark and the Stellar logo">

# Rattle Soroban

</div>

Rattle Soroban compiles a subset of [Rattle](https://github.com/anthropics/rattle)
to WebAssembly (Wasm) for Stellar smart contracts. Write a function and its
rules in the same `.rt` file. A default build runs the upstream Rattle
prover and checks the final Wasm before it writes a contract.

> [!WARNING]
> **Experimental.** Use this compiler for local development and Stellar Testnet.
> Verification covers the rules you declare under [specific assumptions](compiler/soroban.md#proof-boundaries).
> The compiler itself has not been formally verified. Keep real funds out of these examples.

## Requirements

Both installation options run on the same platforms.

- **Linux** needs an x86-64 CPU with AVX2 and glibc 2.39 or newer.
- **macOS 15 or newer** needs Apple Silicon, hardware virtualization and
  Rosetta for Linux.

The [packaged compiler](compiler/README.md#single-file-compiler) includes the
provers and optimizer. You can build offline without Rust, Docker or a
Stellar account.

## Quick start

Choose **one** installation. The [Stellar CLI plugin](#stellar-cli-plugin)
includes the compiler. Choose [standalone](#standalone-compiler) if you
only want the `rattle-soroban` command.

The commands below use the [v0.2.0 release](https://github.com/fazzatti/rattle-soroban/releases/tag/v0.2.0).

Both options install to `~/.local/bin`. If the installer prints an
`export PATH` command, run it once in your current terminal.

### Stellar CLI plugin

Install [Stellar CLI](https://developers.stellar.org/docs/tools/cli/install-cli)
first. It [discovers plugins on `PATH`](https://developers.stellar.org/docs/tools/cli/plugins).
Run this command to install the plugin and its matching compiler.

```sh
curl -fsSL https://github.com/fazzatti/rattle-soroban/releases/download/v0.2.0/install.sh | bash
```

Check the installation, then create and verify a Hello World contract.

```sh
stellar rattle --version
stellar rattle new greeting
cd greeting
stellar rattle build
```

Look for `All functions verified.` and `out/contract.wasm`. After editing
`contract.rt`, run `stellar rattle verify` to check your changes without
replacing the Wasm. The [plugin guide](plugin/) also covers Rust migration.

### Standalone compiler

Use `--standalone` to install just the compiler. This option works without
Stellar CLI.

```sh
curl -fsSL https://github.com/fazzatti/rattle-soroban/releases/download/v0.2.0/install.sh | bash -s -- --standalone
```

Save [hello.rt](examples/hello-world/hello.rt) in an empty directory.
From that directory, check the installation and build the contract.

```sh
rattle-soroban --version
rattle-soroban build hello.rt
```

The compiler verifies the contract and writes `out/hello.wasm`.
See [installation options](compiler/README.md#installation-options) to
choose a directory or verify a download.

## Edit in VS Code

To try [Rattle for Soroban](editor/) locally, [build the VSIX](editor/tests/README.md#build-the-vsix)
and choose **Extensions: Install from VSIX** in the Command Palette.
When the extension is available on the Marketplace, you can find it in
**Extensions** with `@id:fazzatti.rattle-soroban`.

Open `contract.rt` to get live diagnostics, IntelliSense for the supported
Rust syntax and Soroban APIs, and navigation between rules and code.
Press **F12** on an SDK method to open its bundled Rust source. The language
server runs offline without a Cargo workspace.

Place the cursor on a function or `conditions` header to see a short
explanation beside each rule in that block. Move to a single rule to
focus on it. [Read and fold conditions](editor/README.md#read-and-fold-conditions)
shows how to hide the rules while keeping the implementation visible.

Editing works without the CLI. For proofs, [install the compiler](#quick-start)
(version 0.2.0 or later) and save the file. Click **Verify** above a method
to [check that entry and its local calls](compiler/README.md#verify-one-function).
Run **Rattle: Verify Current Contract** to check every method.

## Build locally

To work from source, follow the [Linux](compiler/README.md#linux) or
[macOS](compiler/README.md#macos) setup. Then run these commands at the
repository root. The first build downloads about 925 MB of prover resources.

```sh
make compiler
export PATH="$PWD/plugin:$PWD/target/debug:$PATH"
make -C examples/verified-counter build
```

The build checks the constructor and four methods. Look for
`examples/verified-counter/out/counter.wasm` and the [proof files](examples/verified-counter/README.md#recheck-the-wasm)
in `examples/verified-counter/out/proof/`. In this shell, `stellar rattle` and
`rattle-soroban` use the checkout. You can [keep a release installed alongside it](plugin/README.md#use-a-development-build).

## Read a verified rule

In [the counter source](examples/verified-counter/counter.rt), `increment`
makes two separate promises about the result and the ledger.

```rust
ensures { result == old(instance[COUNT]).unwrap_or(0) + 1 }
ensures { instance[COUNT] == Some(result) }
```

If the stored value is 7, the method must return 8 and store 8. A function
that returned 8 but wrote 9 would fail the second rule. If the entry is
absent, the first increment starts from zero.

### Share a rule between methods

Both getters promise to return a stored count, defaulting to zero. They
read different keys. The counter names these rules once and passes the
key to the group.

```rust
conditions read_count(key: Symbol) {
    reads { instance[key] }
    ensures { result == old(instance[key]).unwrap_or(0) }
}
```

Between its signature and body, `get` uses `apply { read_count(COUNT) }`.
The second getter uses `apply { read_count(GUARDED) }`. Each method must
satisfy the rules for its own key. Follow the [counter walkthrough](examples/verified-counter/README.md#reuse-conditions)
or [combine several groups with an inline rule](compiler/soroban.md#combine-shared-rules-with-a-local-guarantee).
Shared conditions require [compiler 0.2.0 or later](#quick-start).

## Examples

The [examples directory](examples/) lists the contracts, Testnet requirements
and walkthroughs. Start with a local build before deploying. Each example
has its own Makefile and uses Bash and Stellar CLI for Testnet.

## Writing a Soroban contract

Use the [typed Soroban dialect](compiler/soroban.md) for new contracts.
Put `#[contract]` on a struct and `#[contractimpl]` on its implementation.
Use `Env` for storage and ledger access. Specify each method’s behavior
with inline rules, [reusable conditions](compiler/soroban.md#reuse-conditions) or both. The [Stellar compatibility guide](compiler/compatibility.md)
shows which SDK features, syntax and proofs are available.

To call a deployed contract, generate a [typed client](compiler/soroban.md#contract-clients)
from its Wasm. To port a Rust SDK workspace, start with
`stellar rattle migrate --dry-run`. Review the [supported source forms](compiler/README.md#migrate-rust-source)
and check public signatures against the [existing interface](compiler/soroban.md#implement-an-existing-interface).

## How a build works

![Rattle and AnTT check the source, and Z3 checks the linked Wasm. Both must pass before a new file is written.](compiler/build-flow.svg)

**Source verification.** Rattle uses AnTT to prove properties of
[`#[total]` functions](compiler/README.md#rattle-and-soroban-source-files).
For Soroban methods the compiler generates a Rattle model of supported
numeric equalities and effects. Read the exact input in `out/proof/model.rt`.

**Linking and optimization.** The compiler emits Wasm directly. Linking
connects calls such as `env.storage().instance().set(&COUNT, &next)`
to functions provided by the Soroban
host. Contract compilation needs no Rust code generation or Rust linker.
The typed backend emits a canonical module that the verifier can reconstruct.
The numeric backend runs Stellar CLI optimization before verification.

**Wasm verification.** The verifier reads the final instructions and checks
the declared rules with Z3. These can cover results, storage keys,
authorization, events, calls and traps. If either check fails, the compiler
explains the problem and keeps any previous Wasm intact. When it finds a
counterexample, it shows the inputs and state that violate the rule.
The checks rely on [models of the host
and compiler helpers](compiler/soroban.md#proof-boundaries).

## How we check compatibility

`make test-parity` builds the same contracts with the Rust SDK and Rattle,
then runs both Wasm files in separate Stellar hosts. The tests compare
results, errors, authorization trees, event history, ledger changes and
expiry. Transaction simulation checks the ledger keys and access modes.
The same scenarios run again on the migrated sources. A second suite,
[`make test-stellar`](compiler/tests/parity/#compare-stellars-own-examples),
compares ports of contracts from Stellar’s own examples.

Read the [comparison guide](compiler/tests/parity/) for prerequisites,
measured SDK coverage and invocation costs. The [test guide](compiler/tests/)
covers the compiler, protocol and OpenZeppelin reference contracts.

## License

[MIT](LICENSE). This project is independent of Anthropic and the Stellar
Development Foundation. Neither organization sponsors or endorses it.

The Stellar name and [logo](https://stellar.org/brand-resources) are trademarks
of the Stellar Development Foundation. All rights reserved.
