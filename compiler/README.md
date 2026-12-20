# Compiler guide

[Use the package](#single-file-compiler) · [Build from source](#build-the-compiler) · [CLI](#compiler-cli) · [Language](#rattle-and-soroban-source-files) · [Verification](#read-verification-output) · [Implementation](#implementation)

## Single-file compiler

Use the executable built for your operating system and CPU. It includes
Rattle, AnTT, Z3 and the Stellar optimizer. Once you have the file, you can
compile and verify offline.

| Host | Runtime requirements | Default cache |
| --- | --- | --- |
| x86-64 Linux | AVX2, compatible glibc, `libgcc_s`, `tar` and `gzip` | `~/.cache/rattle-soroban/` |
| Apple Silicon macOS | Hardware virtualization and [Rosetta for Linux](#macos) | `~/Library/Caches/rattle-soroban/` |

Both builds produce Soroban Wasm. For Linux, check your glibc version with
`getconf GNU_LIBC_VERSION`. Use a package built on the same or an older
glibc release. There are no native packages for Windows, Intel Macs or ARM Linux.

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

Use an Apple Silicon Mac. The verifier runs the upstream Linux prover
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
| Debian 13, x86-64 under emulation | 1.95.0 | 4.13.3 and 4.15.4 | 27.0.0 |
| macOS 27.0.1, Apple Silicon | 1.88.0 | 5.5.0 | 27.0.0 |

### Build and verify

Run these commands from the repository root. `make compiler` prepares
the prover in `target/prover/` and builds the development executable.
Keep both in the checkout. A plain `cargo build` skips prover setup.

```sh
make compiler
target/debug/rattle-soroban --help
make -C examples/verified-counter build
```

The last command should report `All functions verified.` The Makefile uses
`rattle-soroban` on your `PATH` if present. To select the development
executable for the current shell, run `export PATH="$PWD/target/debug:$PATH"`
from the repository root.

### Create a package

Run this on the target host with the same build tools.

```sh
make package
```

The build produces `target/dist/rattle-soroban` and runs a [smoke test](tests/package.sh)
with a fresh home directory. The test builds the counter, rechecks its
Wasm, rejects an incorrect increment and compares the verified and
unverified output bytes.

- **Linux** bundles the shared libraries needed by the compiler and Stellar CLI
  except for the host C runtime. Build on the oldest glibc version you plan
  to support. If the packager cannot find the Z3 license, set `Z3_LICENSE_FILE`
  to the path of the matching license.
- **macOS** produces a locally signed executable. Distribution signing and
  notarization are separate release steps.

## Compiler CLI

The examples below assume `rattle-soroban` is on your `PATH` and the current
directory contains [`counter.rt`](../examples/verified-counter/counter.rt).

### Build modes

| Command | Checks | Default output |
| --- | --- | --- |
| `rattle-soroban build counter.rt` | Source properties and optimized Wasm | `out/counter.wasm` |
| `rattle-soroban build counter.rt --unverified` | Parse and compile without proofs | `out/unverified/counter.wasm` |

The default build requires at least one `u32` method and an `ensures` clause
on each ordinary function. The optional [constructor](#authorization)
has its own built-in check.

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

### Proof files

To save the proof inputs, build with `--smt-dir`. The counter's `make build`
already does this.

```sh
rattle-soroban build counter.rt --smt-dir out/proof
```

| File in `out/proof/` | Contents |
| --- | --- |
| `model.rt` | The exact source checked by Rattle. |
| `spec.json` | Function signatures and rules for the Wasm verifier. |
| `<function>.smt2` | A solver query for one export, including the Wasm hash. |

To recheck the optimized Wasm against a saved specification, run the
following command. It needs only those two files and the compiler.

```sh
rattle-soroban verify out/proof/spec.json out/counter.wasm
```

`verify` accepts `--verbose` and `--smt-dir <dir>`. It checks the Wasm only.
Run `build` again to repeat the source proof.

## Read verification output

A successful build lists each function once. If a proof only covers
successful returns under specific preconditions, the report says so.
Here is a [counter build](../examples/verified-counter/README.md).

```text
Verifying counter.rt

  ✓ get                   Verified
  ✓ increment             Verified
  ✓ __constructor         Verified
  ✓ restricted_get        Verified
  ✓ restricted_increment  Verified

All functions verified.
  Proofs   out/proof
  ✓ Built out/counter.wasm (756 bytes)
```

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

A counterexample describes one call that violates a rule. The verifier tries
small inputs first to make the failure easier to reproduce. It submits no
transactions.

| Row | Meaning |
| --- | --- |
| `Argument name` | Value supplied to that parameter. |
| `Initial key` | Storage before the call. `0 (absent)` means the key was missing. |
| `Expected result` | Value implied by a failed equality, when the inputs determine one. |
| `Actual result` | Value returned on this path, or `trap` if execution stopped. |
| `Final key` | Storage at the end of the modeled path. |
| `Writes` | Number of attempted writes, including repeated writes to the same key. |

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

Start each `.rt` file with `#![dialect(Rust)]`. Use one function form
throughout the file.

| Form | Use it for | What Rattle receives |
| --- | --- | --- |
| `#[total] pub fn` | Pure numeric functions | Your original source |
| `#[contract] pub fn` | Soroban methods with storage, authorization, events or traps | A generated model of numeric results and storage updates |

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

Place rules between the signature and the function body. For example, these
lines from [`increment`](../examples/verified-counter/counter.rt) cover
both an ordinary call and an overflow.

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

In Soroban rules, compare sums of arguments, instance keys, `u32` literals
and `u32::MAX`. The operators are `==`, `!=`, `<`, `<=`, `>` and `>=`.
The compiler also accepts `≡`, `≠`, `≤` and `≥`. Specification arithmetic
uses wider values so it can describe overflow. Executable addition traps on
overflow. Use storage key names in rules and keep them distinct from arguments.

## Soroban effects

Use `#[contract]` to declare which host operations a method may perform.
The body must implement them. In this example, deleting the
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

A method may return a string literal of up to 1,024 UTF-8 bytes. This
requires `--unverified`. See [Hello World](../examples/hello-world/README.md).

## Implementation

A proof covers the declared properties of one Wasm module. The verifier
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

For Soroban methods, the [translator](src/rattle.rs) maps an argument `x` to
`arg_x` and a numeric storage key `k` to a mutable parameter `slot_k`. The model uses
`slot_k.old` and `slot_k.new` for values before and after a call. A nonzero
read fallback also needs an input for key presence. Rattle checks arithmetic
and postconditions on the success domain. See `model.rt` for the exact input.

### Wasm verification

The [parser](src/compiler.rs) separates [rules](src/spec.rs) from executable
code. The [emitter](src/wasm.rs) writes host imports, memory, exports and
Soroban metadata directly to Wasm. The [CLI](src/main.rs) calls
`stellar contract optimize` on the resulting file. Stellar CLI 27.0.0 marks
this standalone command deprecated, so check its availability when upgrading.

The [decoder](src/verifier/wasm.rs) validates the optimized bytes and their
Soroban interface. The [symbolic executor](src/verifier/machine.rs) models
the host operations. The [checker](src/verifier/inline.rs) uses Z3 to look
for executions that violate the rules, including the numeric properties.

- Malformed arguments and malformed values read from storage must trap.
  Traps must precede writes and events. Normal returns and stored values
  must have valid encodings. These checks apply even outside the preconditions.
- Only a loop-free subset of Wasm is supported, including final calls to
  private helpers introduced by optimization. Unsupported instructions,
  more than 4,096 symbolic paths, timeouts and unknown results stop verification.
- The result depends on the property translation, decoder, symbolic execution
  rules and solver. The two checks do not establish general equivalence
  between source and Wasm.

## Compiler tests

Run from the repository root after [setting up the toolchain](#build-the-compiler).
The [tests](tests/) use the CLI and library, replay proofs and execute Wasm
with Wasmi. They require no signing key and submit no transactions.

```sh
make test
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
```
