# Stellar CLI plugin

Use `stellar rattle` to start a contract, bring over a Rust SDK project or
run the compiler. Builds verify by default. These commands use local files
and do not sign or submit transactions.

## Get the command

Use the [Stellar CLI plugin quick start](../README.md#stellar-cli-plugin).
The default installer puts `stellar-rattle` and its matching compiler in
`~/.local/bin`. If you work from a checkout, follow
[Build locally](../README.md#build-locally) instead.

Check discovery and the compiler version.

```sh
stellar plugin ls
stellar rattle --version
```

Look for `rattle` in the list and `rattle-soroban 0.4.0` in the version
output. If discovery fails, check `command -v stellar-rattle`. The plugin
uses the compiler beside it first, then `rattle-soroban` on `PATH`.

## Start a contract

Run `stellar rattle new --help` to see the command syntax. To create and
verify your first contract, run the following commands in a parent directory.

```sh
stellar rattle new greeting
cd greeting
stellar rattle build
```

This creates a new directory with `contract.rt`, a README and a Git ignore
file. It refuses to replace an existing directory. The `hello` method
returns `Hello, World!` and declares no storage reads. The successful build
prints `All functions verified.` and writes `out/contract.wasm`.

Change only the returned greeting, leaving the `ensures` rule alone. Run
`stellar rattle verify`. It should show the failed rule and leave your
previous Wasm file intact. Restore the greeting before continuing.

The [VS Code extension](../editor/) can use the same installation.
Open `contract.rt` and run **Rattle: Verify Current Contract** on a saved
file to check it without replacing the Wasm.

### Verify one function

With the [local development build](../README.md#build-locally), use this
in the greeting directory.

```sh
stellar rattle verify --function hello
```

Look for two checked conditions and `Verification complete for hello.`
With [Rattle for Soroban](../editor/), you can also click **Verify hello**
above the method in VS Code. See [what a focused proof covers](../compiler/README.md#verify-one-function).

## Work with an existing contract

| Command inside a project | Result |
| --- | --- |
| `stellar rattle verify` | Check the source model and the generated Wasm without writing a module. |
| `stellar rattle verify contract.rt --function hello` | Check `hello` and its local calls. Leave every artifact unchanged. |
| `stellar rattle build --smt-dir out/proof` | Run both checks and save the verified module and proof inputs in a new or empty directory. |
| `stellar rattle verify out/proof/spec.json out/contract.wasm` | Replay the Wasm check on those two files. |
| `stellar rattle build --unverified` | Compile to `out/unverified/contract.wasm` without either proof. |
| `stellar rattle client out/contract.wasm --name GreetingClient` | Print typed declarations for calling the contract. |
| `stellar rattle interface out/contract.wasm --name Greeting` | Print the public interface for an implementation. |

When there is exactly one `*.rt` in the current directory and `rattle/`
combined, the plugin selects it. Otherwise pass the path, for example
`stellar rattle build rattle/vault.rt`. Use `--verbose` to see the
individual proof stages. See the [compiler CLI](../compiler/README.md#compiler-cli)
for options and output paths.

## Review a proof

With the 0.4.0 plugin and matching compiler on `PATH`, try the
[review exercise](../examples/proof-review/) from the repository root.

```sh
session=$(mktemp -d)
stellar rattle verify examples/proof-review/echo.rt --expand --explain --smt-dir "$session/base"
stellar rattle verify examples/proof-review/stronger.rt --compare "$session/base/receipt.json"
stellar rattle verify examples/sep41/token.rt --profile sep41@0.5.2
stellar rattle verify-linked examples/regulated-vault.toml
```

For a failed proof, pass `--counterexample new.json` to `verify`, then
`stellar rattle replay-case file.rt new.json`. A successful replay
reproduces the failure. See the [verification guide](../compiler/verification.md)
for the exact scope and limitations.

## Keep the Rust SDK crate

From this checkout, use the [development compiler](../README.md#build-locally)
and Stellar CLI 30.1.0. In a trusted Rust project with a single contract,
a lockfile and the `wasm32v1-none` target installed, run

```sh
stellar rattle build-sdk Cargo.toml --unverified -o out/unverified/app.wasm
stellar rattle inspect-sdk out/unverified/app.wasm --verbose
```

The first command runs Cargo through Stellar CLI. Project build scripts and
procedural macros can execute. The second prints the protocol, exports,
production host imports and digest. Both check the Wasm and SDK declarations.
Use `--expect-spec previous.wasm` to detect a change in those declarations.
See [build options and proof limits](../compiler/README.md#build-an-existing-rust-sdk-project).
To check behavior against Rattle rules, create and verify a `.rt` port.

## Migrate from Rust

From a Soroban Cargo workspace, first preview the files and the methods that
need rules.

```sh
stellar rattle migrate --dry-run
stellar rattle migrate
```

Open the new `rattle/` directory and review each suggested rule. Complete
the `TODO` items before running `stellar rattle verify` or `stellar rattle build`.
For a single source file, run `stellar rattle migrate src/lib.rs --out port`.
Choose a fresh output directory. Existing Rust and Cargo files stay in place.

To try the full workflow on a sample workspace, start in a directory
where `sdk-demo` does not yet exist.

```sh
stellar contract init sdk-demo
cd sdk-demo
stellar rattle migrate --dry-run
stellar rattle migrate
stellar rattle build
```

The Hello World template from CLI 30.1.0 produces `rattle/hello-world.rt`.
Its suggested rules check the length of the greeting, the `Hello` prefix
and the recipient.

Preview one package with
`stellar rattle migrate --package hello-world --no-default-features --dry-run`.
The [feature options](../compiler/README.md#choose-a-package-and-features)
also include `--features` and `--all-features`. Migration reads local modules
and path libraries, selects active code and expands supported declarative
macros. It skips test items and never runs project build scripts. Review
the [supported SDK subset](../compiler/compatibility.md) and add the rules
your application needs. Read the
[migration guide](../compiler/README.md#migrate-rust-source) for discovery,
checks and limits. Porting source does not move ledger data.

## Use a development build

Keep your installed release on `PATH`. In a separate terminal, follow the
[local setup](../README.md#build-locally). From the checkout root, run
these commands to use the current branch in that terminal.

```sh
make compiler
export PATH="$PWD/plugin:$PWD/target/debug:$PATH"
command -v stellar-rattle
command -v rattle-soroban
```

The paths should end in `plugin/stellar-rattle` and
`target/debug/rattle-soroban`. Check both paths even if the versions
look identical. The installed plugin prefers the compiler beside it,
so adding only `target/debug` leaves `stellar rattle` on the release.

You can now switch to a contract directory and run `stellar rattle build`.
Rerun `make compiler` at the checkout root after changing the compiler.
The plugin script picks up edits immediately. Close this terminal to
return to the release. You can leave your shell profile unchanged.

For a single invocation without changing `PATH`, call the development
compiler directly from the checkout root.

```sh
./target/debug/rattle-soroban build examples/hello-world/hello.rt
```

## How discovery works

[Stellar CLI](https://developers.stellar.org/docs/tools/cli/plugins) runs an
executable named `stellar-rattle` on `PATH`. Its local `plugin ls` command
does not depend on GitHub. Public `plugin search` uses the
`stellar-cli-plugin` GitHub topic. The existing compiler repository can
carry that topic. No separate repository or submodule is required.

Run `make test-plugin` from the repository root with Stellar CLI on `PATH`
to exercise real discovery, scaffolding, migration and verification in
temporary directories.
