# Rattle Soroban compiler

A compiler for a small Rust dialect of Rattle (`.rt`) targeting Stellar
Soroban. It emits optimized Wasm and checks inline specifications against
the exact bytes it writes. Verification uses symbolic execution and Z3.

## Build the compiler

Use Rust with the `wasm32v1-none` target, Stellar CLI with optimization
support, `pkg-config` and a native [Z3](https://github.com/Z3Prover/z3)
installation with its development library. The extended counter was tested locally
with Rust 1.88.0, Stellar CLI 27.0.0 and Z3 5.5.0 on Apple Silicon.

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

## Compiler CLI

```text
rattle-soroban build <file.rt> [--unverified] [--smt-dir <dir>] [-o <file.wasm>] [--verbose]
rattle-soroban verify <spec.json> <file.wasm> [--smt-dir <dir>] [--verbose]
```

### Build modes

Run the compiler from the directory containing your source. These commands
use the same parser, code generator, linker and Wasm optimizer.

| Command | What happens | Default output |
| --- | --- | --- |
| `rattle-soroban build counter.rt` | Checks every function and publishes only after all proofs pass. | `out/counter.wasm` |
| `rattle-soroban build counter.rt --unverified` | Skips proof generation and verification, including inline specifications. | `out/unverified/counter.wasm` |

The default build requires `ensures` on each ordinary function and supports
`u32` results. The [address constructor](#soroban-effects) has a built-in
proof. Missing specifications fail the build. The optional `--verify` flag
selects the default explicitly.

`--unverified` still checks source syntax and compiles executable instructions,
including authorization, storage and event calls. It cannot be combined with
`--verify` or `--smt-dir`. A successful unverified build says nothing about
whether the properties hold. Use the [failing examples](../examples/verification-failures/README.md)
to compare both modes against the same source.

- `-o` selects an explicit Wasm path in either mode. Choosing the same
  path for both builds will replace the previous file on success.
- `--smt-dir` saves `spec.json` and one SMT-LIB query per export after
  successful verification. A failed proof leaves earlier outputs in place.
- `verify` checks an existing Wasm against a saved manifest in process. It
  works without the source, a network connection or an external solver
  command. Review the manifest to see which properties are checked.

The compiler accepts `#![dialect(Rust)]` and `#[contract]` functions with
up to 32 named `u32` parameters. A function returns a `u32` expression
using constants, immutable locals, checked addition, parentheses and instance
storage, or a string literal of up to 1024 UTF-8 bytes. Storage keys use
one to nine ASCII letters, digits or underscores. Keys named in clauses must
also be identifiers. String functions support unverified builds only.

## Read verification output

In a terminal, successful checks appear in green, failures in red and
skipped verification in yellow. The symbols and labels also work in plain
text. Set `NO_COLOR=1` to disable color. Redirected output is plain unless
you request color with `CLICOLOR_FORCE=1`. `NO_COLOR` takes precedence.

Each `Verified` line means Z3 found no execution that violates the function's
specification under the [verification model](#implementation). If a function
only has to succeed when its preconditions hold, that restriction appears
beside its name. This example shows a local build of the verified counter.

```text
Verifying counter.rt

  ✓ get                   Verified
      Read-only access to count
  ✓ increment             Verified
      May read count
      May modify count
  ✓ __constructor         Verified
      Stores the supplied address in owner
  ✓ restricted_get        Verified
      Read-only access to guarded
  ✓ restricted_increment  Verified
      Requires authorization from owner
      May read owner, guarded
      May modify guarded
      Emits Increment once with the returned value

All functions verified.
  Proofs   out/proof
  ✓ Built out/counter.wasm (885 bytes)
```

Check the final status before using the Wasm. A failed build leaves any
earlier module in place. `verify` checks an existing module, so it never
prints a new build path.

- **Verification failed** with a **Counterexample** means the verifier
  found a specific execution that breaks a rule. Start with the highlighted
  clause, then compare the inputs, return value and storage changes. For an
  equality that fixes the return value from inputs or initial storage, the
  report calculates the expected result. A range can admit many values.
- **Verification inconclusive** means Z3 could not reach a decision, for
  example because of a timeout. The compiler stops without claiming a proof
  or inventing a counterexample.

Use `--verbose` with `build` or `verify` for the Wasm SHA-256, Z3 version,
symbolic path counts, postcondition counts and proof scope. `UNSAT` means
the solver found no counterexample. The hash identifies the bytes checked
in that run, even if verification failed.

### How to read a counterexample

A counterexample is one possible execution of the optimized Wasm that
violates a rule. The verifier tries to show small inputs and empty storage
when they reproduce the failure. The values come from the solver's model.
No transaction takes place.

| Row | Meaning |
| --- | --- |
| `Argument name` | Value supplied to that function parameter. |
| `Initial key` | Value before the call. `0 (absent)` means the key was missing and `old(key)` evaluates to zero. |
| `Expected result` | Value required by a failed equality such as `result == price + fee`. A range alone supplies no single expected value. |
| `Actual result` | Value returned by the Wasm on this path, or `trap` if execution stopped. |
| `Final key` | Value of that storage key at the end of the modeled path. |
| `Writes` | Number of attempted storage writes, including repeated writes to the same key. |

The names come from the function's arguments and modeled storage keys.
Functions without storage omit the storage rows. Authorization and event
checks can add call counts, topics and payloads. Compare the [counter and
total examples](../examples/verification-failures/README.md#compare-two-counterexamples).

## Inline specifications

| Syntax | Meaning |
| --- | --- |
| `requires { ... }` | All preconditions together define when the function must return successfully. Without them it must succeed for all typed inputs. |
| `ensures { ... }` | Every postcondition must hold on that success domain. `result` is the returned value. |
| `traps_if { ... }` | Any listed condition requires a Wasm trap before any storage write. When supplied, the trap and success domains must be disjoint and cover all typed inputs. |
| `old(k)` | Initial value of instance key `k` in an `ensures` clause. An absent key means zero. |
| `k` | Initial value in a precondition or trap condition. In a postcondition it means a present, well-typed final value. It never grants permission to write. |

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
must precede all writes and events. Writes must use canonical values and
permitted keys. Successful returns must be canonical. These
checks apply even outside the success domain.

## Soroban effects

Write the restrictions above the body and the host calls inside it.
The verifier checks the host calls in the optimized Wasm. An omitted call
can fail verification even if the numeric result is correct.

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

The optional `__constructor` accepts one `Address` and stores it once
under the matching instance key. The verifier reserves that key across
all methods and checks the constructor on the linked Wasm. Only this
constructor accepts an address. The constructor, host calls and their effects
are checked in the default build.

`requires_auth { owner }` checks that every successful path calls
[Soroban authorization](https://developers.stellar.org/docs/build/smart-contracts/example-contracts/auth)
exactly once for the stored address, before any write or event. The proof
assumes a successful constructor and an available owner slot. It checks
the effects before the call and models the rest of the invocation with
authorization granted. A denial traps at the host call. Soroban enforces
signatures, replay prevention and account policies.

### Storage

| Clause | Meaning |
| --- | --- |
| `reads { count }` | The only instance key the function may look up is `count`. |
| `reads { }` | No instance storage reads, including existence checks. |
| `modifies { count }` | The function may write `count` and no other key. |
| No `modifies` clause | No storage writes. This is the default for getters. |

`reads` and `modifies` are independent upper bounds. A getter can declare
`reads { count }` alone. An increment that reads and updates the same key
uses both clauses. Without `reads`, the verifier permits reads of any modeled
key for the function. An explicit list must include the address key read
by `auth::require`. Looking up an absent key counts as a read.

Mentioning a key in `ensures` never grants write permission. Even writing
the original value requires `modifies`. Use `ensures` to specify the final
value. Neither storage clause requires that an access actually occur.

### Events

`emits { Saved(result) }` requires exactly one [contract event](https://developers.stellar.org/docs/build/smart-contracts/example-contracts/events)
on each successful return. Its single short symbol topic must be `Saved`
and its `u32` payload must equal the return value. `emits { Saved }` checks
the topic and permits any `u32` payload. Event symbols use one to nine
ASCII identifier characters. Without `emits`, publishing an event fails
verification. Trapping paths must never publish. Each effect clause may
appear once per function.

## Implementation

The [parser](src/compiler.rs) separates executable code from [properties](src/spec.rs).
The [Wasm emitter](src/object.rs) produces a relocatable object with host imports
and the Soroban interface. The [linker template](src/link/) lets
`stellar contract build --optimize` link it in a temporary directory.

The [native checker](src/verifier/inline.rs) consumes declarations and the
final Wasm bytes. The [decoder](src/verifier/wasm.rs) validates the module
with `wasmparser` and checks its Soroban interface.
The [symbolic executor](src/verifier/machine.rs) uses Rust bindings to Z3 and
models instance storage, address authorization, topic vector construction
and event publication. It supports a loop-free instruction subset including
final calls from exports to private leaf helpers introduced by optimization.
Unsupported operations, more than 4096 symbolic paths, solver timeouts and
unknown results fail verification.

A proof applies to the checked module and its stated properties. It trusts
the property translation, validator, decoder, symbolic execution rules,
Z3 and [modeled host semantics](https://github.com/stellar/rs-soroban-env/blob/a522edd7e2a742a2e268cfa37308a9aa1d49d505/soroban-env-common/env.json).
It assumes available ledger state, sufficient budget and correct host execution.
It leaves TTL, fees, scheduling and general compiler correctness outside the
model. This prototype is independent of upstream Rattle and AnTT.

## Compiler tests

Keep Rust tests and helpers in [compiler/tests](tests/). The integration
tests use the public library and CLI, verify saved proofs and run freshly
built Wasm with Wasmi independently of the symbolic verifier.

Run these checks from the repository root. They require no signing key.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```
