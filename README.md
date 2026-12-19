# Rattle Soroban

A compiler for a small Rust dialect of Rattle (`.rt`) targeting Stellar
Soroban. It emits optimized Wasm and checks inline specifications against
the exact bytes it writes. Verification uses symbolic execution and Z3.

## Build the compiler

Use Rust with the `wasm32v1-none` target, Stellar CLI with optimization
support, `pkg-config` and a native [Z3](https://github.com/Z3Prover/z3)
installation with its development library. The tested versions are Rust
1.96.0, Stellar CLI 26.1.0 and Z3 5.1.0 on Apple Silicon.

The compiler links to the shared Z3 library for all builds. Keep the
library available when running the binary. On macOS install the native
dependencies with Homebrew.

```sh
brew install z3 pkgconf
```

From the repository root, check that the library is discoverable and build.

```sh
pkg-config --modversion z3
rustup target add wasm32v1-none
cargo build --locked
target/debug/rattle-soroban --help
```

## Examples

Each directory is a separate project with a source file, build command,
tests and README. Run these commands from the repository root.

| Project | What it covers | Build |
| --- | --- | --- |
| [Hello World](examples/hello-world/README.md) | A string return value | `make -C examples/hello-world build` |
| [Verified counter](examples/verified-counter/README.md) | Instance storage, overflow and formal verification | `make -C examples/verified-counter build` |

Use `make test` inside either project to execute its Wasm in Node.js
with a mock host. The counter README also explains Testnet replay.
Keep future examples in their own `examples/<name>/` directories.

## Compiler CLI

```text
rattle-soroban build <file.rt> [--verify] [--smt-dir <dir>] [-o <file.wasm>]
rattle-soroban verify <spec.json> <file.wasm> [--smt-dir <dir>]
```

- The compiler writes `out/<stem>.wasm` relative to the working directory
  unless you supply `-o`.
- **Inline clauses trigger verification automatically.** Use `--verify`
  to require specifications even if the source has none. Every export in
  a verified module must return `u32` and have an `ensures` clause.
- `--smt-dir` also enables verification. It exports a parsed `spec.json`
  and one SMT-LIB counterexample query per export after all checks pass.
- A failed proof exits unsuccessfully and leaves any previous Wasm untouched.
  Check the exit status before using a build. A file from a prior run may
  still exist.
- `verify` checks an existing module against a saved manifest in process.
  It works without a source checkout, network connection or external
  solver command. Review the manifest since it determines which properties
  are checked. A successful proof does not establish the file's provenance.

The compiler accepts `#![dialect(Rust)]` and `#[contract]` functions with
up to 32 named `u32` parameters. A function returns a `u32` expression
using constants, immutable locals, checked addition, parentheses and instance
storage, or a string literal of up to 1024 UTF-8 bytes. Storage keys use
one to nine ASCII letters, digits or underscores. Keys named in clauses must
also be identifiers. String functions support unverified builds only.

## Inline specifications

| Syntax | Meaning |
| --- | --- |
| `requires { ... }` | All preconditions together define when the function must return successfully. Without them it must succeed for all typed inputs. |
| `ensures { ... }` | Every postcondition must hold on that success domain. `result` is the returned value. |
| `traps_if { ... }` | Any listed condition requires a Wasm trap before any storage write. When supplied, the trap and success domains must be disjoint and cover all typed inputs. |
| `old(k)` | Initial value of instance key `k` in an `ensures` clause. An absent key means zero. |
| `k` | Initial value in a precondition or trap condition. In a postcondition it means a present, well-typed final value and permits writes to that key. |

Clauses compare nonnegative sums of arguments, storage values, `u32` literals
and `u32::MAX`. The operators are `==`, `!=`, `<`, `<=`, `>` and `>=`.
The aliases `≡`, `≠`, `≤` and `≥` are accepted. Sums in specifications
use widened arithmetic so overflow is observable. Executable addition traps
on overflow. A clause refers to storage by a key used by the function, never
by its local binding. Argument and storage names must be unambiguous.

The checker rejects impossible preconditions and unreachable trap clauses.
With preconditions alone, the result and success of excluded calls remain
unspecified. These clauses add **no runtime guards**. The function body must
implement the verified behavior. A weak postcondition only proves what it says.

The success and trap domains use canonical `u32` arguments and absent or
canonical initial storage. Separate checks over arbitrary raw words require
malformed arguments and malformed values actually read to trap. Every trap
must precede all writes. All writes must use canonical values and keys
permitted by postconditions. Successful returns must be canonical. These
checks apply even outside the success domain.

## Implementation

The [parser](src/compiler.rs) separates executable code from [properties](src/spec.rs).
The [Wasm emitter](src/object.rs) produces a relocatable object with host imports
and the Soroban interface. The [linker template](src/link/) lets
`stellar contract build --optimize` link it in a temporary directory.

The [native checker](src/verifier/inline.rs) consumes declarations and the
final Wasm bytes. The [decoder](src/verifier/wasm.rs) validates the module
with `wasmparser` and checks its Soroban interface.
The [symbolic executor](src/verifier/machine.rs) uses Rust bindings to Z3 and
models a loop-free instruction subset and three instance-storage host calls.
Unsupported operations, more than 4096 symbolic paths, solver timeouts and
unknown results fail verification.

A proof applies to the checked module and its stated properties. It trusts
the property translation, validator, decoder, symbolic execution rules,
Z3 and [modeled host semantics](https://github.com/stellar/rs-soroban-env/blob/a522edd7e2a742a2e268cfa37308a9aa1d49d505/soroban-env-common/env.json).
It assumes available ledger state, sufficient budget and correct host execution.
It leaves TTL, fees, scheduling and general compiler correctness outside the
model. This prototype is independent of upstream Rattle and AnTT.

## Compiler tests

Use the build dependencies above and Node.js (tested with 22.11.0).
The workspace tests include the counter's separate deployment checks.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
```
