# Compiler guide

[Use the package](#single-file-compiler) · [Stellar CLI plugin](../plugin/) · [Migrate Rust](#migrate-rust-source) · [Build from source](#build-the-compiler) · [CLI](#compiler-cli) · [Soroban](soroban.md) · [Numeric subset](#rattle-and-soroban-source-files) · [Verification](#read-verification-output) · [Reusable proofs](verification.md) · [Implementation](#implementation)

## Single-file compiler

Both the [Stellar CLI plugin](../README.md#stellar-cli-plugin) and
[standalone installation](../README.md#standalone-compiler) use the
same executable. You can also [create a local package](#create-a-package).
Pick the executable built for your operating system and CPU. It includes
Rattle, AnTT, Z3 and the Stellar optimizer. Once you have the file, you can
compile and verify offline.

| Host | Runtime requirements | Default cache |
| --- | --- | --- |
| x86-64 Linux | AVX2, glibc 2.39 or newer, `libgcc_s`, `tar` and `gzip` | `~/.cache/rattle-soroban/` |
| Apple Silicon macOS 15 or newer | Hardware virtualization and [Rosetta for Linux](#macos) | `~/Library/Caches/rattle-soroban/` |

Both builds produce Soroban Wasm. For Linux, check your glibc version with
`getconf GNU_LIBC_VERSION`. Use a package built on the same or an older
glibc release. There are no native packages for Windows, Intel Macs or ARM Linux.

### Installation options

The [quick start](../README.md#quick-start) installs the plugin and compiler
together or the compiler alone. To review the installer first, download
`install.sh` from your chosen [GitHub release](https://github.com/fazzatti/rattle-soroban/releases).
Read it, then run `bash install.sh` for the plugin or `bash install.sh --standalone`
for the compiler alone.

The installer verifies each download and leaves existing files and your
shell profile intact. It defaults to `~/.local/bin`. For a second version,
choose an empty directory and add it to the front of `PATH` in this shell.

```sh
bash install.sh --bin-dir "$HOME/.local/rattle/bin"
export PATH="$HOME/.local/rattle/bin:$PATH"
stellar rattle --version
```

For a manual installation, download all six release files into an empty
directory and run `shasum -a 256 -c SHA256SUMS`. This checks the files
against the checksums on GitHub. Copy `rattle-soroban-linux-x86_64` or
`rattle-soroban-macos-arm64` to a directory on `PATH` as `rattle-soroban`.
For the plugin, copy `stellar-rattle` beside it. Use `chmod +x` on each
executable. The macOS binary is ad hoc signed and has no Apple notarization.

To uninstall, remove the executables you installed. You can also remove
their cache directories when no compiler is running.

### Use a local package

After [creating the package](#create-a-package), run these commands from
the repository root to use it in the current shell.

```sh
export PATH="$PWD/target/dist:$PATH"
rattle-soroban --help
```

You can also copy just `target/dist/rattle-soroban` to a directory already
on your `PATH`. On first use the [launcher](prover/launcher.rs) extracts
the tools into a separate cache directory for that build. Allow about
230 MiB for the executable and 910 MiB for the cache. On Linux, set
`XDG_CACHE_HOME` to an absolute path to change the cache location.

## Build the compiler

Choose [Linux](#linux) or [macOS](#macos), then [check the toolchain](#check-the-toolchain).
The first build downloads about 925 MB of proof resources. Allow several
GB of temporary space.

### Linux

Use x86-64 Linux with glibc and an AVX2-capable CPU.

1. Install [Rust 1.88 or newer and Cargo](https://rustup.rs/).
2. Install the build tools, Z3 development files and Stellar CLI runtime
   libraries. These commands target Debian 13.

   ```sh
   sudo apt install build-essential pkg-config libz3-dev curl ca-certificates perl tar zstd gzip
   sudo apt install libdbus-1-3 libudev1 libssl3t64
   ```

3. Install [Stellar CLI for Linux](https://developers.stellar.org/docs/tools/cli/install-cli),
   then [check the toolchain](#check-the-toolchain).

For other distributions, use the equivalent packages. The Rust bindings
require Z3 4.13.3 or newer.

### macOS

Use an Apple Silicon Mac running macOS 15 or newer. The verifier runs the upstream Linux prover
with macOS virtualization and Apple's Rosetta translation runtime.

1. Install [Xcode Command Line Tools](https://developer.apple.com/documentation/xcode/installing-the-command-line-tools)
   with `xcode-select --install` if `xcode-select -p` reports no active installation.
2. Check for `/Library/Apple/usr/libexec/oah/RosettaLinux/rosetta`.
   If it is missing, install [Rosetta](https://support.apple.com/en-us/102527)
   with `softwareupdate --install-rosetta`.
3. Install [Rust 1.88 or newer and Cargo](https://rustup.rs/).
4. Install the remaining tools with [Homebrew](https://brew.sh/) and rustup.

   ```sh
   brew install stellar-cli z3 pkgconf
   rustup component add llvm-tools-preview
   ```

If you already have `llvm-objcopy`, set `OBJCOPY` to its absolute path
instead of installing the LLVM component.

### Check the toolchain

Run these checks on either host. The Stellar CLI must support optimizing
an existing Wasm file.

```sh
rustc --version
cargo --version
pkg-config --modversion z3
stellar contract optimize --help
```

| Tested environment | Rust | Z3 | Stellar CLI |
| --- | --- | --- | --- |
| Debian 13, x86-64 under emulation | 1.95.0 | 4.13.3 and 4.15.4 | 27.0.0 and 30.1.0 |
| macOS 27.0.1, Apple Silicon | 1.88.0 | 4.15.4 and 5.5.0 | 27.0.0 and 30.1.0 |

These are tested combinations. The separate [Rust SDK comparison suite](tests/parity/)
uses Rust 1.96.0 with `wasm32v1-none` and Stellar CLI 30.1.0.

### Build and verify

Run these commands from the repository root. `make compiler` prepares
the prover in `target/prover/` and builds the development executable.
Keep both in the checkout. A plain `cargo build` skips prover setup.

```sh
make compiler
export PATH="$PWD/target/debug:$PWD/plugin:$PATH"
rattle-soroban --version
make -C examples/verified-counter build
```

The last command should report `All functions verified.` Putting the
development build first on `PATH` also lets `stellar rattle` use this
checkout instead of any earlier installation.

### Choose a resource objective

Typed Soroban builds default to `--optimize-for cpu`. Both objectives
can keep small private records, collections and byte edits inside Wasm.
The CPU plan favors fewer host calls. With `--optimize-for memory`, the
compiler can delay the first 64 KiB page until a method or branch needs
it. Some contracts can run entirely without that page. Short keys and
checked map reads can then require more host calls. Compare the RPC
instruction and memory counters for both builds on the same inputs.

```sh
mkdir -p target/token
rattle-soroban build examples/sep41/token.rt --optimize-for memory \
  --smt-dir target/token/proof -o target/token/token.wasm
rattle-soroban verify target/token/proof/spec.json target/token/token.wasm
```

Both commands should report `All functions verified.` The memory setting
is recorded in the typed proof manifest. A manifest without the setting
selects the CPU plan. Replay reconstructs that specific plan and checks
the complete module. A different plan can produce the same bytes when
no transformation applies. The optional flag applies only to typed
Soroban builds. It leaves the SDK spec, stored values and entry points
unchanged. See [storage and arithmetic](soroban.md#resource-objectives)
and the [SEP-41 measurement instructions](../examples/sep41/README.md).

### Create a package

Run this on the target host with the same build tools.

```sh
make package
```

The build produces `target/dist/rattle-soroban` and runs a [smoke test](tests/package.sh)
with a fresh home directory. The test builds the counter and vault, replays their
Wasm checks, rejects an incorrect increment, generates a client and interface,
and compares verified and unverified output bytes.

- **Linux** bundles the shared libraries needed by the compiler and Stellar CLI
  except for the host C runtime. Build on the oldest glibc version you plan
  to support. If the packager cannot find the Z3 license, set `Z3_LICENSE_FILE`
  to the path of the matching license.
- **macOS** produces a locally signed executable for use on your Mac.

## Compiler CLI

The examples below assume `rattle-soroban` is on your `PATH` and the current
directory contains [`counter.rt`](../examples/verified-counter/counter.rt).
[Install version 0.2.0 or later](../README.md#quick-start) to use the
[named conditions](soroban.md#reuse-conditions) shared by its getters.

Run `rattle-soroban --version` to check the installed version. With the
[plugin](../plugin/), use `stellar rattle` in place of `rattle-soroban`.
The plugin can also start a project with `stellar rattle new greeting`.

### Build modes

| Command | Checks | Default output |
| --- | --- | --- |
| `rattle-soroban build counter.rt` | Rattle model and final Wasm | `out/counter.wasm` |
| `rattle-soroban verify counter.rt` | Rattle model and final Wasm | No module written |
| `rattle-soroban verify counter.rt --function increment` | Both checks for `increment` and its local calls | No files written |
| `rattle-soroban build counter.rt --unverified` | Parse and compile without proofs | `out/unverified/counter.wasm` |
| `rattle-soroban verify out/proof/spec.json out/counter.wasm` | Replay saved rules against this Wasm | No module written |

For [typed Soroban contracts](soroban.md), including every example here,
declare at least one rule per export, including the constructor. The
[compact numeric form](#inline-specifications) requires an `ensures` clause
on each ordinary function. Its optional [constructor](#authorization) has
a built-in check.

`--unverified` skips both proofs. The executable still contains the storage,
authorization and event calls in the function body. Try the
[deliberately broken contracts](../examples/verification-failures/README.md)
to compare the two modes.

| Option | Use |
| --- | --- |
| `-o <file.wasm>` | Choose an output path. A successful build replaces any file there. |
| `--smt-dir <dir>` | Save the specification, proof queries and typed proof receipt in a new or empty directory for whole-contract verification. |
| `--expand` | Show applied definitions before proving. |
| `--optimize-for cpu\|memory` | Build or verify the typed CPU or memory artifact. CPU is the default. |
| `--explain` | Report checked scope, properties, assumptions and Wasm digest. |
| `--compare <receipt.json>` | Recheck a previous whole-contract baseline and require its promises to survive. |
| `--profile sep41@0.5.2` | Add the local token checklist and its positive cases. |
| `--counterexample <new.json>` | Save a reproducible symbolic violation when available. |
| `--verbose` | Show individual proof diagnostics and the Wasm hash. |
| `--verify` | Explicitly select the default. Cannot be combined with `--unverified`. |

### Review typed proofs

The [verification guide](verification.md) walks through the 0.4.0
commands, imports, proof boundaries and output files. All review options
require verification. Use `verify file.rt --function name --expand --explain`
for focused feedback. Omit `--function` for a receipt, comparison or profile.
A saved specification plus Wasm runs the Wasm check only. Select the profile
again when rebuilding from source.

Two additional commands work offline.

- `rattle-soroban verify-linked manifest.toml [--verbose] [--smt-dir new-directory]`
  rebuilds the pinned [vault scenario](../examples/regulated-vault.toml).
- `rattle-soroban replay-case file.rt case.json [--optimize-for cpu|memory] [--host-test new.rs]`
  reproduces a violation and optionally emits an SDK test for a
  self-contained scalar case. Try the [review exercise](../examples/proof-review/).

### Build an existing Rust SDK project

Use `build-sdk` from this checkout to keep an ordinary Rust SDK crate intact.
The [five-lap demo](../examples/pace/) compares two real Cargo feature
selections with one separately proved implementation. A [multi-package
workspace](tests/parity/#sdk-workspace-with-an-imported-contract) builds
a dependency at the path expected by `contractimport!` before compiling
the caller. Check the interface and bytes of both modules on upgrades.
Use a **trusted** project. Cargo can run its build scripts and procedural
macros, read project configuration and download dependencies. The compiler
uses Stellar CLI 30.1.0, a Rust toolchain with `wasm32v1-none`, an existing
`Cargo.lock` and the contract’s actual sources. In the repository root, with
the local compiler on `PATH`, try the [Rust 2024 example](tests/parity/patterns/lib.rs).

```sh
rustup toolchain install 1.96.0 --profile minimal --target wasm32v1-none
RUSTUP_TOOLCHAIN=1.96.0 rattle-soroban build-sdk compiler/tests/parity/Cargo.toml --unverified --package reference-patterns
rattle-soroban build compiler/tests/parity/patterns/contract.rt -o out/patterns.wasm
rattle-soroban inspect-sdk out/patterns.wasm --expect-spec out/unverified/reference_patterns.wasm --verbose
```

Expect seven functions and `Matching contractspecv0 entries.` The Rust
contract uses guard retries, ranges and let chains. The second command that
builds a guest checks the Rattle rules on the separate `.rt` implementation.
The two artifacts have the same SDK declarations and can have different
instructions. Only the `.rt` build has undergone those proofs.

For a Rust project with third-party libraries, [the SDK dependency check](tests/parity/#rust-dependency-example)
compares the complete bytes and runs the project in a metered host. Both
example calls exceed the default CPU allowance. Check resource use as
well as the specification before deploying a build.

| Input | Behavior |
| --- | --- |
| `Cargo.toml` or `--manifest-path Cargo.toml` | Pass one regular manifest. The build runs from its directory. Relative output and comparison paths use the calling directory. |
| `--package name` | Select the contract crate from a workspace. The build must produce exactly one Wasm in a fresh output directory. |
| `--profile name` | Choose a Cargo profile. Stellar CLI defaults to `release`. Keep overflow checks enabled to compare checked integer operations. |
| `--features 'alpha beta'`, `--no-default-features` | Activate features and optionally disable defaults. Use `--all-features` alone for the full set. |
| `--unverified` | Required on `build-sdk`. Calls `stellar contract build --optimize=true --locked` and validates the resulting bytes. No proof is generated. |
| `-o file.wasm` | Override `out/unverified/<artifact>.wasm`. Validation happens before replacing this file. Keep it outside Cargo’s build cache. |
| `--expect-spec other.wasm` | On either SDK command, inspect both artifacts and require an exact match of the decoded specification entries. |
| `--verbose` | Show exports, host imports and SHA-256. Building also prints the Stellar CLI log. |

`inspect-sdk` reads the files without executing code. It checks the supported
Wasm features, a single protocol 30 environment record, production host
function signatures, absence of a start function and agreement between
exported function names, arities and the contract specification. Comparison
includes documentation, parameter names, field order, external type names
and events. Entry order and byte-identical duplicate declarations do not
matter. The check cannot determine whether two bodies use the same storage
layout, charge the same fees, enforce authorization or return the same values.
Test existing state and callers with [paired execution](tests/parity/).
Neither command deploys or modifies ledger state.

`build` and `verify` never fall back to Cargo. To add rules, port the
contract with [migration](#migrate-rust-source) and verify the `.rt` artifact.
Unsupported language constructs need a manual translation for this route.

### Migrate Rust source

Run from a Rust SDK workspace or package. The first command reports a plan
and the methods that still need specifications. The second creates a new
`rattle/` directory with a `<package>.rt` file for each contract.

```sh
rattle-soroban migrate --dry-run
rattle-soroban migrate
```

For a standalone file, choose an unused output path. The file stem
determines the generated name.

```sh
rattle-soroban migrate src/lib.rs --out port
rattle-soroban build port/lib.rt --unverified
```

Review the `.rt` file. A suggested equality for a getter or a counter
describes the code the tool recognizes. Decide what the contract should do,
including who may call it and what should happen on failure. Complete all
`TODO` items, add any required [loop rules or bounds](soroban.md#verifying-a-vector-loop)
and run `rattle-soroban verify port/lib.rt`. A successful
`rattle-soroban build port/lib.rt` then writes `out/lib.wasm`.

| Input | What migration reads |
| --- | --- |
| Directory or `Cargo.toml` | The root package and listed workspace members, including path-component globs and exclusions. It selects library packages with a direct `soroban-sdk` dependency and reads `[lib].path` or `src/lib.rs`. A binary-only tool in the same workspace is skipped. Selecting just that binary reports an error. |
| `.rs` file | That source and the local modules it declares. No manifest is needed. |

A declared library whose source is missing or redirected still stops
migration. In a workspace with a contract and a CLI, run
`rattle-soroban migrate . --package my-contract --out port` to write the
selected library to `port/my-contract.rt`. Substitute the Cargo package
name. No contract is installed and no ledger entry changes.

Migration handles the [supported language subset](compatibility.md).
It omits `#[test]` items and `#[cfg(test)]` modules. It strips Rust
[lint levels](soroban.md#modules-traits-and-generic-helpers) from parsed
declarations, including those selected by `cfg_attr` in adjacent files.
It checks `#![cfg(test)]` inside an adjacent file. Production
`mod prices;` reads exactly one of `prices.rs` and `prices/mod.rs`.
Nested modules resolve beneath the declaring module. The emitted `.rt`
keeps the module structure, source comments and item documentation inline.
A missing or ambiguous module, redirected file, `#[path]` override or
unsupported configuration stops the plan before it writes anything.
Migration never runs Cargo, build scripts or external procedural macros.

For examples without a ledger, compare [the queue guest](tests/parity/ring/lib.rs)
with its [annotated version](tests/parity/ring/contract.rt). The `reads {}`
rule excludes undeclared reads. For an example that also specifies the
returned values, [typed slots](tests/parity/slots/contract.rt) require
a saturating balance update and preservation of the old value. Run
`rattle-soroban verify compiler/tests/parity/slots/contract.rt` from
the repository root. Both `credit` and `activate` should verify.

#### Review suggested SDK rules

Migration recognizes complete method bodies. For example, a contract
upgrade can copy a stored administrator to a new key if that key is empty.
The constructor does not run again on upgrade. Check both cases even if a
fresh deployment sets both keys. For two unit variants of the same
`#[contracttype]` enum, the suggested rules for this pattern include

```rust
reads { instance[DataKey::Admin], instance[DataKey::NewAdmin] }
requires { instance[DataKey::Admin].is_some() }
traps_if { instance[DataKey::Admin].is_none() }
requires_auth { instance[DataKey::Admin].unwrap() }
ensures { instance[DataKey::Admin] == old(instance[DataKey::Admin]) }
modifies { instance[DataKey::NewAdmin] }
ensures { old(instance[DataKey::NewAdmin]).is_some() || instance[DataKey::NewAdmin] == old(instance[DataKey::Admin]) }
ensures { old(instance[DataKey::NewAdmin]).is_none() || instance[DataKey::NewAdmin] == old(instance[DataKey::NewAdmin]) }
```

The last two rules require copying into an empty slot and preserving an
existing successor. The [migration tests](tests/migration/sdk_rules.rs)
change the signer, skip the copy and overwrite the successor. Each change
must produce a counterexample with the original rules.

| Recognized SDK pattern | What to check in the suggested rules |
| --- | --- |
| A typed `u32` counter with a signer, published value or instance lifetime extension | Check the signer separately from the address in the storage key. Confirm the overflow or limit boundary, stored total and event payload. |
| A record counter, default state or paused counter | Check initial field values, both updated fields, the condition on the pause reply, authorization and the order of published fields. A failed pause query can also stop the call. |
| A direct projection, typed literal or branch returning a contract error | Verify the field or variant and the rejected branch. For example, the [Stellar checks](tests/parity/#compare-stellars-own-examples) require the odd-input rule on the even-number rejection example. |
| A checked sum or a counter returning a contract error at a limit | `requires` states when local checks succeed. `traps_if` excludes success on the failure inputs. Test the precise error code on the host. |
| A direct client call returning a `u32` | `calls` binds the target and ordered arguments. `result == response(0)` ties the return to the reply. Verify the callee separately. |
| A lifetime extension or an authorized Wasm update | Check the key, storage class, thresholds or `BytesN<32>` argument. `modifies` and `uses` grant permissions. They do not guarantee the host extends a lifetime or installs code. |

For methods with pending rules, `migrate --dry-run` can also suggest
questions about authority, the returned delegate, required renewals and
price rounding. For example, an unannotated `balance` may need `renews`
if refreshing a live record is mandatory. These prompts never add laws to
the contract. Bind storage and [select the promises](verification.md#reuse-a-rule)
after deciding which behavior callers need.

Unknown statements and keys that may alias need manual review. A proof
checks the stated [properties](soroban.md#proof-boundaries). Decide
independently whether the stored signer should hold that authority.
To retain the verified Wasm, source model and per-method SMT queries,
run `rattle-soroban build port/lib.rt --smt-dir out/proofs`.

The [Stellar suite](tests/parity/#compare-stellars-own-examples)
requires proofs for 40 ports. It takes 19 directly from migration and
adds reviewed rules to the other 21. Each port must produce the same
Wasm before and after adding the specifications. For example, a
[batch of swaps](soroban.md#match-a-batch-of-requests-to-offers)
has a proof for the call at two arbitrary indices and separate
induction queries in `induction/multi_swap/`.
For example, the [token](tests/parity/stellar/rules/token.rules)
specifies the inclusive lifetime of an allowance. The
[liquidity pool](tests/parity/stellar/rules/liquidity_pool.rules)
relates a withdrawal to its old reserves and the balances the token
contracts report. Each review supplies rules only. The runner inserts
them into a copy of the migrated file, verifies the result and checks
that annotation left the executable Wasm unchanged.

For a [checked range sum](soroban.md#checking-an-unsigned-range-sum),
the same `--smt-dir` also holds six induction queries under
`induction/<method>/`. Check the Wasm digest on each file. Both proof
passes check the original loop against the proposed result, including
the first overflowing addition. A per-item vector rule instead produces
a file such as `record.item.smt2` next to `record.smt2`.

### Choose a package and features

From the repository root, preview the [Unicode example](tests/parity/alphabet/lib.rs)
without generating files.

```sh
rattle-soroban migrate compiler/tests/parity --package reference-alphabet --no-default-features --dry-run
```

The plan selects one library with seven exports. Drop `--dry-run` and
specify a fresh `--out` directory to write a port. Nothing is deployed.
For a manifest input, `--features 'a,b c'` adds named features,
`--no-default-features` omits the root defaults and `--all-features`
selects all root features. Use the same feature set when building the Rust
reference. A standalone `.rs` file has no package feature graph.

The [selection tests](tests/migration/features.rs) cover release builds
for `wasm32v1-none`. The compiler evaluates `cfg`, `cfg_attr` and `cfg!`,
including target conditions. It discards inactive files and items before
expanding local macros. It combines requests on a shared local dependency,
including defaults, aliases, optional dependencies and weak forwarding
such as `rates?/fast`. A weak request alone leaves the dependency inactive.
Unresolved configuration that can affect the output stops migration.
For build-script variables, Cargo's external dependency graph or external
procedural macros use [the SDK build](#build-an-existing-rust-sdk-project).

Local `path` dependencies under the selected workspace can supply
[shared contract interfaces and helpers](tests/migration/dependencies.rs).
Migration follows ordinary `[dependencies]` and paths inherited from
`[workspace.dependencies]`, including package renames. For example,
`rates = { package = "fees", path = "../fees" }` makes `rates::Quote`
available in the importing crate. Select the common parent workspace,
not one of the siblings. Each reachable library appears once in the
resulting source. An imported library with no `cdylib` target supplies
source only. Cycles, redirected dependency directories, paths beyond
the root and graphs over 64 dependencies are rejected.

Run `SDK_TOOLCHAIN=1.96.0 make test-stellar` to exercise the shared
trait in both the callee and caller from [Stellar's examples](tests/parity/#compare-stellars-own-examples).
For `add_with(address, 19, 23)` the call returns `42`. An overflow aborts
the call. The two contract files include their own copy of the interface.
No shared library is deployed. Re-run migration after changing a dependency.
Use the explicit SDK build for generated code and dependencies outside
the supported dialect.

The compiler resolves [local imports, traits and generic helpers](soroban.md#modules-traits-and-generic-helpers)
before proposing rules. A trait default exported by the SDK needs its own
specification. An override replaces that default. Review any TODO before
verification. Choose `--out` to avoid an existing destination.

A migration can keep [local declarative macros](soroban.md#local-declarative-macros)
and [methods on ordinary structs](soroban.md#local-methods-and-constructors).
Only selected macro arms contribute code. Calls from a generated body
still have to satisfy authorization, storage and return rules. A helper
named like an exported method stays attached to its own receiver.

For [file macros](soroban.md#import-a-local-contract), a workspace migration
resolves literal paths from each package under the selected workspace.
An individual `.rs` or `.rt` file uses its directory as the root. The CLI
reads regular Wasm files, checks the module and any declared digest, and
embeds the data before compiling. The migrated source and saved proof
input are self-contained. Editing an imported file requires a new build.
Library callers supply their own roots to `embed_contract_files` before
`compile`. The in-memory compiler never resolves files implicitly.

When the contract exposes [its own specification bytes](soroban.md#sdk-specification-bytes),
use the Cargo package as the migration input. Rattle reads the library
name, including a custom `[lib].name`, to preserve the full SDK paths
inside those bytes. A standalone input that needs a local type path
can supply `#![crate_name = "reference_schemas"]` as in [this example](tests/parity/schemas/contract.rt).
That name affects schema readers. It has no effect on ledger keys.
Keep an explicit `-> ()` when the original method declared one. The
`interface` command distinguishes one `Void` output from no outputs.

The translator compiles the plain and annotated sources with Rattle to
check that suggestions preserve executable bytes. If it cannot express
the rules, it leaves the working source and lists the missing rules.
That check cannot establish equivalence with a Rust binary or the intended
policy. Before upgrading a deployment, compare both contracts' public
interfaces, encoded keys, errors and state transitions. The
[paired tests](tests/parity/) demonstrate that process. Inspect
[integer types in storage](soroban.md#integer-behavior) before upgrading an
older Rattle build. The [Stellar suite](tests/parity/#compare-stellars-own-examples)
checks migrations of existing projects, including a two-sided swap, a
time lock and a contract account. Migration does not modify Rust files,
upgrade contracts or transfer stored data.

### Generate a client

Run `rattle-soroban client out/counter.wasm --name Counter` to print typed
declarations for the contract. The default trait name is `Client`.
See [Contract clients](soroban.md#contract-clients) to call it.

### Implement an existing interface

Run `rattle-soroban interface out/counter.wasm --name Counter` to print
the full contract declarations, including constructor, callbacks and events.
The default trait name is `Interface`. Use these declarations to
[check an implementation](soroban.md#implement-an-existing-interface).

### Verify one function

From [the counter directory](../examples/verified-counter/), run either
command with compiler 0.2.0 or later.

```sh
stellar rattle verify counter.rt --function increment
```

The standalone equivalent is `rattle-soroban verify counter.rt --function increment`.
In VS Code, click **Verify increment** above the method.

The compiler type-checks the whole file and builds the same Wasm in memory.
A syntax or type error anywhere in the file stops the check. Both proof
stages start at `increment`. An unrelated entry can fail its own proof
without blocking this one.

| What the selected function calls | What the verifier checks |
| --- | --- |
| Private helper or local view | Its implementation is part of the caller’s proof. |
| Another public method | The call runs inside the caller’s proof. The callee’s own rules are also checked once as a public entry. |
| External contract | The call and its declared response in the caller. The remote implementation stays outside the proof. |

The report groups calls by caller. In the [vault](../examples/vault/vault.rt),
`deposit` calls `enter`, a private helper. The report lists `enter` under
**Local calls** and shows its token transfers under **External calls**.
The compiler follows both sides of each branch, so a conditional call can
bring another public method into scope. Recursion remains unsupported.

Use `verify` without `--function` to check every entry point. In the
[compact numeric form](#authorization), the built-in check for the address
constructor requires this whole-contract command. Typed Soroban constructors
can be selected with `--function __constructor`.

Verified builds, `--smt-dir` and replay always cover the entire module.
A focused check cannot publish a Wasm file or update saved proofs.

### Proof files

Rattle's [theorem step](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/bazel/proofs.bzl#L225-L232)
produces a theorem for the source model. The [compiler](src/prover.rs)
requests it as `contract.theorem`, checks that Rattle exited successfully
and wrote a fresh, nonempty file, then removes the temporary files.

Rattle Soroban generates the checklist and can save the inputs for replay.
Use `--smt-dir` with a fresh directory to save these files. The counter's
`make build` already does this and archives the previous build on success.
From a fresh example directory you can also invoke the compiler directly.

```sh
rattle-soroban build counter.rt --smt-dir out/proof
```

| File in `out/proof/` | Contents |
| --- | --- |
| `model.rt` | The exact source checked by Rattle. |
| `spec.json` | Rules and signatures. Typed builds include the full contract source. |
| `<function>.smt2` | A solver query for one export, including the Wasm hash. For a [terminal vector loop](soroban.md#verifying-a-vector-loop), this checks the entry. |
| `<function>.item.smt2` | For a terminal vector loop, a second query checks the transition for any in-range index. |
| `<function>.context.smt2` | A per-context account policy check, where applicable. |
| `induction/<function>/<step>.smt2` | An individual inductive obligation, such as initialization or a transition. |
| `queries.json` | Typed builds list the module, specification and query digests for [offline replay](#replay-a-proof-bundle). |

To recheck the final Wasm against a saved specification, run the
following command. It needs only those two files and the compiler.
For typed Soroban modules keep the compiler build that produced them.
The verifier reconstructs the canonical bytes, including `rattlever`.
A version bump changes those bytes even when the instructions match.

```sh
rattle-soroban verify out/proof/spec.json out/counter.wasm
```

With a JSON specification and a Wasm file, `verify` replays the Wasm check
only. To repeat both checks without writing a new module, run
`rattle-soroban verify counter.rt`. Both forms accept `--verbose` and
`--smt-dir <dir>`. Z3 can reorder equivalent
conditions when it prints a query. Compare the Wasm hash, specification
and verification result when checking a replay. The text of the `.smt2`
files can differ.

For typed exports, `--smt-dir` saves the conjunction of the assertions
checked for a counterexample. SMT-LIB `let` bindings share repeated
expressions, for example when several conditions read the same slice.
Running `z3 out/proof/record.smt2` on a successful `record` proof should
give `unsat`. Use the filename of the export you built. Saving the
query changes neither the contract nor the checks run by the compiler.

The checker first requires a successful path under the input constraints.
For a large set of constraints, Z3 can sometimes rule out a violation
even with those constraints removed. Only `unsat` on that stronger
claim suffices. A time limit, `unknown` or a possible violation there
leads to the full check. The replay file contains the obligation that
closed the proof. A comment immediately after the Wasm hash identifies
a stronger obligation proved without domain assumptions. In every other
case the query retains the full domain. Reachability is a separate check
and always uses that domain.

### Replay a proof bundle

Typed builds also write `queries.json`. It lists the SHA-256 digests of
the module, the saved specification and each counterexample query that
belongs to this build. Entry, `.item`, `.context` and induction queries have
distinct names in their headers. Use a fresh output directory to keep
queries from separate builds apart. A failed write to the index can leave
partial output, including the specification and some queries. Treat that
build as failed and retry in a fresh, writable directory. The CLI writes
the requested Wasm only after verification and the requested proof export
succeed.

From this repository, replay a trusted local bundle with the Z3 CLI.

```sh
python3 -B compiler/tests/parity/resources/replay.py --bundle out/proof out/counter.wasm
```

The [runner](tests/parity/resources/replay.py) compares the index with the
exported functions and files before solving. A missing or changed query,
`sat`, `unknown` or a timeout fails the run. The index catches accidental
mixing of builds. It provides no independent attestation of who produced
the files. Use `verify` above to reconstruct the obligations and check for
a successful execution.

## Read verification output

Each checkmark below a method corresponds to a declared condition. The line
number points to its source. For a [reusable group](soroban.md#reuse-conditions),
the heading also identifies the application and its arguments. The
[focused counter check](#verify-one-function) prints the following result.

```text
Verifying increment in counter.rt

  ✓ increment             Verified
    ✓ L33   reads { instance[COUNT] }
    ✓ L34   modifies { instance[COUNT] }
    ✓ L35   requires { instance[COUNT].unwrap_or(0) < u32::MAX }
    ✓ L36   traps_if { instance[COUNT] == Some(u32::MAX) }
    ✓ L37   ensures { result == old(instance[COUNT]).unwrap_or(0) + 1 }
    ✓ L38   ensures { result > old(instance[COUNT]).unwrap_or(0) }
    ✓ L39   ensures { instance[COUNT] == Some(result) }

Verification complete for increment.
```

Read the conditions together. For example, `requires` defines the inputs
on which the method must succeed. A checkmark there says the implementation
meets that obligation under the combined preconditions. The caller can still
supply a value outside that range. `reads` and `modifies` limit access to
the listed entries. They never force an access.

A failed focused check marks the conditions contradicted by the displayed
counterexample with `✗`. A dot (`·`) leaves the condition undecided. Several
rules can describe one ordered event or authorization sequence. In that
case the report can identify a mismatch in the sequence as a whole.
In the whole-contract report, an undefined expression identifies its
source clause. For example, guard `total / n` in an `ensures` clause
when `n` can be zero.

A successful whole-contract check ends with `All functions verified.`
If verification fails, the previous Wasm stays in place. Check the command's
exit status before using a file from `out/`.

| Message | What to do |
| --- | --- |
| `Verification failed` | Read the highlighted rule and compare it with the counterexample when one is available. |
| `Invalid specification` | Check that the preconditions and trap conditions describe possible inputs. |
| `Verification inconclusive` | A proof is still open or timed out. Run with `--verbose` to investigate. |
| `Verification stopped` | Check the reported setup or input error. |
| `Verification skipped` | Build again without `--unverified` if you need a proof. |

### How to read a counterexample

A counterexample describes one call that violates a rule. For typed contracts
the verifier prefers an example that succeeds on initially empty storage
when one exists. It shows scalar values it can explain and omits opaque
host objects. It submits no transactions.

| Row | Meaning |
| --- | --- |
| `Argument name` | Value supplied to that parameter. |
| `Initial key` | Storage before the call. `0 (absent)` means the key was missing. |
| `Expected result` | Value implied by a failed equality, when the inputs determine one. |
| `Actual result` | Value returned on this path, or `trap` if execution stopped. |
| `Final key` | Storage at the end of the modeled path. |
| `Writes` | Number of attempted writes, including repeated writes to the same key. |

For a [reusable condition](soroban.md#reuse-conditions), the first line
locates the rule inside its group. The application line names the method's
binding, such as `read_count(COUNT) applied on line 27`. In the
[counter](../examples/verified-counter/README.md#check-both-bindings), both
getters refer to lines 12 and 13. Compare the bound key with the key
the method actually reads before changing a shared rule.

Authorization and event failures can also show call counts, topics and
payloads. [Compare two counterexamples](../examples/verification-failures/README.md#compare-two-counterexamples)
to see how the report changes with the contract.

### Diagnostics

Use `--verbose` or `make build VERBOSE=1` to see Rattle and Wasm results
separately. An open Rattle proof includes its input and diagnostic. The
Wasm report includes the SHA-256 hash, Z3 version and, on success, the
conditions and paths checked. `UNSAT` means Z3 found no counterexample
under the [verification assumptions](#implementation).

Terminals show passes in green, failures in red and skipped verification
in yellow. Redirected output defaults to plain text. `NO_COLOR=1` disables
color even when `CLICOLOR_FORCE=1` is set.

## Rattle and Soroban source files

For new contracts, follow the [typed language guide](soroban.md). The examples
start with `#![dialect(Rust)]` and `#![soroban]`, then use the Rust SDK's
contract struct, implementation block and `Env` parameter. A single
`#![no_std]` header or [conditional guest header](soroban.md#which-parts-are-rattle) selects the same typed dialect. See
[Stellar compatibility](compatibility.md) before porting a Rust contract.

| Form | Use it for | What Rattle receives |
| --- | --- | --- |
| `#[contract]` struct with a `#[contractimpl]` block | Typed protocol 30 contracts | Supported scalar equalities and structural effects |
| `#[total] pub fn` | Pure numeric functions | Your original source |
| `#[contract] pub fn` | Compact numeric contracts using named instance keys | Numeric results and storage updates |

The sections below explain the original numeric forms. The typed dialect
also accepts older [free-function declarations](soroban.md#alternative-declarations).

### Plain Rattle

This function returns its input for every `u32`. The [AnTT](https://github.com/anthropics/rattle/blob/3237c1496bb7566637d2bacf51c67d8c984d4e56/rattle/docs/GUIDE.md#contracts)
expression `result ≡ x` states that property.

```rust
#![dialect(Rust)]

#[total]
pub fn identity(x: u32) -> u32
    ensures { result ≡ x }
{
    x
}
```

The supported subset includes immutable `let` bindings, parentheses,
integer literals, checked addition and up to 32 named `u32` arguments.
Each public function must satisfy its own specification.

## Inline specifications

Place rules between the signature and the function body. These rules from
the [numeric regression fixture](tests/fixtures/legacy/counter.rt) cover an
ordinary increment and an overflow. For the current example, see
[typed specifications](soroban.md#specifications).

```rust
requires { count < u32::MAX }
traps_if { count == u32::MAX }
ensures { result == old(count) + 1 }
ensures { result > old(count) }
ensures { count == result }
```

| Clause | Meaning |
| --- | --- |
| `requires` | The function must succeed when all preconditions hold. Without preconditions this covers every valid input. |
| `ensures` | Each rule must hold on those successful calls. `result` is the returned value. |
| `traps_if` | A matching call must trap before a write or event. This is a Soroban extension. |
| `old(count)` | In `ensures`, read the value before the call. A missing key counts as zero. |
| `count` | Use the initial value in `requires` and `traps_if`. In `ensures` the final value must be present and well typed. |

Preconditions constrain the proof. They add no runtime checks. With
`requires` alone, the function may return any value or trap outside those
preconditions. When `traps_if` is present, the success and trap conditions
must cover all valid inputs without overlapping. Impossible preconditions
and unreachable trap clauses fail verification.

In compact numeric rules, compare sums of arguments, instance keys, `u32` literals
and `u32::MAX`. The operators are `==`, `!=`, `<`, `<=`, `>` and `>=`.
The compiler also accepts `≡`, `≠`, `≤` and `≥`. Specification arithmetic
uses wider values so it can describe overflow. Executable addition traps on
overflow. Use storage key names in rules and keep them distinct from arguments.

## Soroban effects

In the compact numeric dialect, `#[contract]` marks each exported function.
The body must implement the declared effects. In this example, deleting the
`auth::require("owner")` call causes verification to fail even though
`save` still returns the correct number.

```rust
#![dialect(Rust)]

#[contract]
pub fn __constructor(owner: Address) {
    storage::set("owner", owner);
}

#[contract]
pub fn save(value: u32) -> u32
    requires_auth { owner }
    reads { owner }
    modifies { total }
    emits { Saved(result) }
    ensures { total == result }
    ensures { result == value }
{
    auth::require("owner");
    storage::set("total", value);
    events::emit("Saved", value);
    value
}
```

### Authorization

The optional `__constructor` accepts one `Address` and stores it once under
a key with the same name. That key is reserved for authorization.

`requires_auth { owner }` requires exactly one authorization request on every
successful path, before any write or event. The proof assumes the constructor
succeeded and the owner key is available. A denied request traps at the host
call. [Soroban](https://developers.stellar.org/docs/build/smart-contracts/example-contracts/auth)
enforces signatures, account policies and replay prevention.

### Storage

`reads` and `modifies` set independent limits. A getter that only reads
`count` needs just `reads { count }`.

| Declaration | Permitted access |
| --- | --- |
| `reads { count }` | Read only `count`. Checking whether a key exists counts as a read. |
| `reads { }` | No reads. |
| Omit `reads` | Read any modeled key for the function. |
| `modifies { count }` | Write only `count`. Writing the same value still counts. |
| Omit `modifies` | No writes. |

Neither list requires the method to access a key. Use `ensures` to specify
the final value. A rule about the final value never grants write permission.
If you list reads, include the address key used by `auth::require`.

Use `storage::get_or_default("count", 0)` to read a value with a fallback.
Keys contain one to nine ASCII letters, digits or underscores. Keys used in
rules must also be valid identifiers.

### Events

`emits { Saved(result) }` requires exactly one [event](https://developers.stellar.org/docs/build/smart-contracts/example-contracts/events)
on each successful call. The topic must be `Saved` and the `u32` payload
must equal the return value. Use `emits { Saved }` to allow any `u32` payload.

Omitting `emits` forbids events. A trapping call must never publish an event.
Topics use one to nine ASCII identifier characters. Each effect clause can
appear once per method.

### String results

The numeric subset accepts literal strings of up to 1,024 UTF-8 bytes only
with `--unverified`. Use [typed strings](../examples/hello-world/hello.rt)
to check the returned value in a verified build.

## Implementation

A proof covers the declared properties of one Wasm module. See the
[typed proof boundaries](soroban.md#proof-boundaries) for which rules each
pass checks and what it assumes about other contracts. The verifier
assumes that the ledger state is available, the invocation has sufficient
budget and the host implements the [modeled operations](https://github.com/stellar/rs-soroban-env/blob/a522edd7e2a742a2e268cfa37308a9aa1d49d505/soroban-env-common/env.json).
Fees, entry lifetimes, scheduling and correctness of the compiler's
translation are outside the proof.

### Rattle prover

The [setup script](prover/prepare.sh) checks the SHA-256 of the
[rattleup archive](https://github.com/mikamika06/rattleup/releases/tag/rattle-3237c1496)
for [Rattle revision 3237c1496](https://github.com/anthropics/rattle/commit/3237c1496bb7566637d2bacf51c67d8c984d4e56).
If the archive returns HTTP 404 or 410, [recovery](prover/bootstrap.py)
uses Python 3 to read the Linux proof files from the pinned
[v0.2.0 distribution](https://github.com/fazzatti/rattle-soroban/releases/tag/v0.2.0).
It verifies the complete release file before reading the embedded data.
It never executes the old release. Both hosts use that same Linux prover.
On macOS the setup script still builds the runner from its pinned source.
Both paths check the revision and the [reported bootstrap hash](https://github.com/anthropics/rattle/issues/13).
A digest mismatch or a different download error stops the build.
The prebuilt proof libraries are trusted inputs.

For an offline prover setup, put the original `rattle-x86_64-linux.tar.zst`
or the v0.2.0 `rattle-soroban-macos-arm64` file in `RATTLE_DOWNLOADS`.
The original archive takes priority. Include `elfuse.tar.gz` on macOS.
The SDK CLI and Cargo dependencies have their own caches.

The [proof driver](src/prover.rs) runs Rattle's `theorem` step with the
upstream automatic tactic. It requires a successful exit and a fresh theorem.
On Linux the prover runs natively. On macOS a [patched](prover/elfuse.patch)
[elfuse runner](https://github.com/sysprog21/elfuse/tree/560f954fac94912669171008d0d6b018b81b4760)
runs the same x86-64 executable for the duration of the proof. The patch
adjusts memory limits and paging. The runner is part of the trusted runtime.

The default timeout is 180 seconds per Rattle invocation. Set
`RATTLE_PROVER_TIMEOUT_SECONDS` to a positive integer to adjust it.
A timeout stops the build without a proof.

For compact numeric methods, the [translator](src/rattle.rs) maps an argument `x` to
`arg_x` and a numeric storage key `k` to a mutable parameter `slot_k`. The model uses
`slot_k.old` and `slot_k.new` for values before and after a call. A nonzero
read fallback also needs an input for key presence. Rattle checks arithmetic
and postconditions on the success domain. See `model.rt` for the exact input.

### Wasm verification

For typed modules, the [backend](src/soroban/backend/) emits canonical Wasm
with protocol 30 imports and Stellar XDR metadata. The [verifier](src/soroban/proof/)
checks the module and lifts its instruction stream without running the
Stellar optimizer. A change to any byte requires a new verified build.

For example, the two SDK expressions `x == y` on `i32` and `u32` can
share one instruction sequence. They still require different tags on
entry. The [emitter](src/soroban/backend/compact.rs) shares identical
helper bodies, bypasses simple forwarders, folds constants and copies,
and [inlines](src/soroban/backend/inline.rs) small operations whose
arguments already occur in stack order. When two public leaves have the
same arity and identical code, including locals, the [method table](src/soroban/backend/methods.rs)
can point both names at one function. When a single-use adapter moves
into its caller, the compiler relocates the calls inside it and regenerates
the exact instruction bytes for replay. Each exported method retains its
own rules and typed call sites.

For a [private record](tests/parity/revisions/contract.rt) with simple
fields, a constructor and its accessors can reduce to local assignments.
`update(4, 9, true)` returns `(4, 9, false, true)`. Assignment takes
a snapshot. Evaluating an unused field can still trap. This [pass](src/soroban/frontend/constants/aggregates.rs)
requires straight-line code with known reads and copies, with no observer
of raw handle identities in the connected methods. Helpers referenced by
an induction or specification remain available. The public specification
and stored data retain their SDK encodings.

The [local analysis](src/soroban/backend/moves.rs) can redirect a read
to an immutable, already initialized source slot. Assigning a new value
to either slot can require a separate snapshot. An immediately consumed
integer comparison can supply the native condition of `if`. Returning
the Boolean as a value still uses a full Soroban word. The decoder
checks the source slot or predicate and reconstructs the typed steps.

For 64- and 128-bit primitive integers, a contract that already uses
the [numeric accessors](src/soroban/backend/words.rs) for arithmetic
can reuse them for comparisons. This removes `obj_cmp` only when the
entire module can do without that import. For example, in
[debit](tests/parity/amounts/contract.rt), a balance of 40 and an
amount of 7 still return 33. A negative amount still traps. Equal
high words require a second, unsigned comparison of the low words.
Import savings apply to every invocation, while the cost of accessing
large numbers depends on the values and the number of comparisons.
Measure both for the intended workload.

For SDK `I256` and `U256`, the compiler tries small tagged operands before
calling the host. The [vault](../examples/vault/vault.rt) widens two
bounded amounts for multiplication. When the compiler can establish the
range of every factor, it can compute the four product limbs in Wasm and
drop the multiplication import. A caller-supplied wide operand can keep
that import. See the [proof assumptions](tests/compiler_proofs/README.md#wide-sdk-values).

Use the [RPC comparison](tests/parity/resources/rpc/) to check both
objectives against identical inputs. For CPU, compare the sums of the
reported instructions. For memory, compare the sums of the per-call
peaks. A method using ten times as many Rust instructions has ten times
the weight in the CPU result. Report initialization and error cases
separately. A simulation's instruction allowance and fee bid cannot tell
you how many instructions the contract used.

The [tuple adapter](src/soroban/backend/arithmetic_tuple.rs) recognizes
consecutive primitive operations on identical local operands. It keeps
the input limbs in Wasm, isolates each optional failure in its own block
and performs one final vector construction. A call between the operations,
an operand change or an observable raw handle requires the general path.
Explicit low-level access to linear memory also prevents this sharing
across the affected call graph. Layout of compiler scratch space is
internal. Use typed SDK calls for persistent data.

[Closed integer expressions](soroban.md#integer-constants) are evaluated
at each operation's declared width. A rotation of an eight-bit mask
remains eight bits even when the enclosing constant casts it to `u32`.
Compare [amounts](tests/parity/amounts/) and [limits](tests/parity/limits/)
with the [invocation and first-upload reports](tests/parity/resources/).

In `amount >= 0` or `amount < 0` with `i64` or `i128`, only the sign
matters. The compiler can compare the high limb of an `i128` without
reading the low one. It still evaluates `amount` once. A computed
right-hand side retains its own evaluation and error behavior.

If the guest already uses a [bulk constructor](src/soroban/backend/empty.rs),
`Vec::<u32>::new(&env)` and `Bytes::new(&env)` can request an empty
object from the corresponding bulk import. The host sees a zero offset
and length and returns a fresh handle each time. For example, two new
vectors are empty and pushing 7 onto one leaves the other empty.
Explicit `host::vec_new()` and `host::bytes_new()` retain their named
imports. These choices can change resource charges and diagnostic traces
while keeping the SDK values, public interface and ledger data intact.

The [loop planner](src/soroban/backend/linear/cycles.rs) compares every
private allocation against its expanded address and capacity. If the
stride is constant throughout, the loop counter can select a distinct
address per iteration. This includes the last guard even when the body
is skipped. Growing capacities or overlapping nested allocation plans
can require expansion. No user option is needed.

Casts and checked conversions between integers of up to 32 bits work
directly on the tagged input. A checked conversion tests the destination
range before retagging. A truncating cast keeps the destination bits
and extends the sign when needed. Unsigned `carrying_mul_add` uses
[Wasm arithmetic](src/soroban/backend/products/carry.rs) for the full
intermediate. A caller can unpack its two words into locals or return
the SDK tuple. For wide operations the compiler shares the upper
product when multiple sites need it.

When a method can return a tuple from several branches, the verifier
retains each field and its guard across early returns. The
[parsing guest](tests/parity/parsing/contract.rt) checks the relationship
between the parsed value and the error code on every successful path.
These transformations leave the contract spec, storage keys, event
layout and external calls intact. Recheck resource limits after rebuilding.

An ordered list generated with the canonical bytes records the typed
operation and position of each site, even when several operations
consume no instructions. The [decoder](src/soroban/backend/lift.rs)
checks the positions, operands and exact encodings against that plan.
It never guesses the source type from the number of a shared helper.
The [independent instruction checks](tests/compiler_proofs/) exercise
selected transformations, including both shared and inline comparisons.

For the numeric subset, the [parser](src/compiler.rs) separates [rules](src/spec.rs) from executable
code. The [emitter](src/wasm.rs) writes host imports, memory, exports and
Soroban metadata directly to Wasm. The [CLI](src/main.rs) calls
`stellar contract optimize` on the resulting file. Stellar CLI 27.0.0 and 30.1.0 mark
this standalone command deprecated, so check its availability when upgrading.

The [decoder](src/verifier/wasm.rs) validates the optimized bytes and their
Soroban interface. The [symbolic executor](src/verifier/machine.rs) models
the host operations. The [checker](src/verifier/inline.rs) uses Z3 to look
for executions that violate the rules, including the numeric properties.

- Malformed arguments and malformed values read from storage must trap.
  Traps must precede writes and events. Normal returns and stored values
  must have valid encodings. These checks apply even outside the preconditions.
- The numeric decoder supports a loop-free subset of Wasm, including final calls to
  private helpers introduced by optimization. Unsupported instructions,
  more than 4,096 symbolic paths, timeouts and unknown results stop verification.
- The result depends on the property translation, decoder, symbolic execution
  rules and solver. The two checks do not establish general equivalence
  between source and Wasm.

## Compiler tests

Run `make prove-core` to check [compiler kernels](tests/compiler_proofs/)
against separate instruction-level specifications. A successful run
prints `UNSAT` for each equivalence query. The negative controls detect
changed arithmetic and ordering instructions, incorrect underscore
ordering in short symbols, a different storage selector,
overlapping stores, swapped high and low 128-bit words, an accepted tie
in the pace example and a stricter predicate on a mutable borrow. The arithmetic
counterexample is also replayed on Wasmi. The proofs cover the named kernels
and their adapters. An individual contract still needs its own rules.
For Rust arithmetic use [the integer comparison](tests/integer_methods/).
For the SDK inventory use [the paired guests](tests/parity/). Try
`make -C examples/shipping demo` to run a [verified batch quote](../examples/shipping/)
with a native SDK client and check rejected writes locally. For a complete
SDK trait implementation, `make -C examples/credits demo` exercises
[TokenInterface](../examples/credits/) and its generated client. The demo
leaves Alice with 70 credits and Bob with 23 after two burns.

Run from the repository root after [setting up the toolchain](#build-the-compiler).
The [tests](tests/) use the CLI and library, replay proofs and execute Wasm
with Wasmi. They require no signing key and submit no transactions. The
[test guide](tests/README.md) covers the separate Stellar SDK host tests,
the compiler coverage gate and interoperability with OpenZeppelin.

```sh
make test
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```
