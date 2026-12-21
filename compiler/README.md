# Compiler guide

[Use the package](#single-file-compiler) · [Stellar CLI plugin](../plugin/) · [Migrate Rust](#migrate-rust-source) · [Build from source](#build-the-compiler) · [CLI](#compiler-cli) · [Soroban](soroban.md) · [Numeric subset](#rattle-and-soroban-source-files) · [Verification](#read-verification-output) · [Implementation](#implementation)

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
| `--smt-dir <dir>` | Save the specification and proof queries. Requires verification. |
| `--verbose` | Show individual proof diagnostics and the Wasm hash. |
| `--verify` | Explicitly select the default. Cannot be combined with `--unverified`. |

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
| Directory or `Cargo.toml` | The root package and listed workspace members, including path-component globs and exclusions. It selects packages with a direct `soroban-sdk` dependency and reads `[lib].path` or `src/lib.rs`. |
| `.rs` file | That file, with a contract struct and its implementation together. No manifest is needed. |

Migration handles the [supported language subset](compatibility.md).
It omits `#[test]` items, `#[cfg(test)]` modules and Rust `allow` lint
attributes. It checks an adjacent module’s `#![cfg(test)]` before ignoring
the file, including when the module has a custom name. It does not compile
Cargo dependencies, run build scripts, expand arbitrary macros or combine
production modules. An unsupported package blocks the plan before writing.
Choose `--out` to avoid an existing destination.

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
Use `--smt-dir` to save these files. The counter's `make build` already
does this.

```sh
rattle-soroban build counter.rt --smt-dir out/proof
```

| File in `out/proof/` | Contents |
| --- | --- |
| `model.rt` | The exact source checked by Rattle. |
| `spec.json` | Rules and signatures. Typed builds include the full contract source. |
| `<function>.smt2` | A solver query for one export, including the Wasm hash. For a [terminal vector loop](soroban.md#verifying-a-vector-loop), this checks the entry. |
| `<function>.item.smt2` | For a terminal vector loop, a second query checks the transition for any in-range index. |

To recheck the final Wasm against a saved specification, run the
following command. It needs only those two files and the compiler.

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
`#![no_std]` header selects the same typed dialect. See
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
It checks the executable against the [reported bootstrap hash](https://github.com/anthropics/rattle/issues/13).
The prebuilt proof libraries are trusted inputs.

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
