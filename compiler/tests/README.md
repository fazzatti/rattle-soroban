# Testing the compiler

Follow the [compiler setup](../README.md#build-the-compiler) and run commands
from the repository root. These checks require no signing key or network
transactions.

| Command | What it checks |
| --- | --- |
| `make test` | Language, diagnostics, SDK syntax, migration, code generation and Wasm replay |
| `make prove-core` | [Instruction-level properties](compiler_proofs/) and mutated programs that must fail |
| `make test-host` | Contract calls, host operations, storage, events, authorization and upgrades |
| `make test-sep41` | The [token](../../examples/sep41/) profile and contract semantics in both compiler modes |
| `make verify-examples` | The example proofs, their saved queries and the regulated vault scenario |
| `make test-unicode` | [Unicode tables and operations](unicode/) on all valid scalar values |
| `make test-plugin` | Stellar CLI discovery and command forwarding |
| `make test-release` | Repository layout, documentation, deployment scripts with stub tools, installer and release checks |
| `make coverage` | Compiler line and function coverage |

Use a focused test while editing. For example, `cargo test --locked --test
integer_methods` checks [integer operations](integer_methods/), and `cargo
test --locked --test parity_cases` checks the [Rattle fixtures](parity/).
For editor commands, see the [extension test guide](../../editor/tests/).

## Stellar SDK host

The [test host](host/Cargo.toml) has its own lockfile and Rust toolchain.
Install Rust 1.96.0. The verified tests also need the local prover.

```sh
make compiler
RUSTUP_TOOLCHAIN=1.96.0 make test-host
make test-sep41
```

The [host runner](host.sh) verifies the earlier release modules for
[upgrades](host/tests/upgrades/) and checks the set of observed production
operations against the upstream catalog. The SDK builds its test modules
from the same Rattle inputs in Cargo's temporary build directory. The
[entry point tests](host/tests/entrypoints/) exercise the emitted Wasm.

The [token checks](host/tests/sep41.rs) run against verified CPU and memory
builds of one source. They check return values, allowance expiry, stored
values and their lifetimes, events, authorization and failed operations.
The tests use the local SDK host.

## Soroban verification

Follow the [verification guide](../verification.md) to build a complete
bundle, replay each expected solver outcome and compare two source versions.
For the Rust tests, start at the repository root with the
[prover resources](../README.md#build-the-compiler) and Z3 prepared.

Run `make verify-examples` for a complete local reproduction. It requires
`z3` on `PATH`, Python 3.11 or newer and the compiler toolchain. This
[driver](verify_examples.py) also compares the memory build to the CPU
receipt for each source and runs the linked fixture. Every invocation
must finish successfully. A witness query needs SAT, a violation query
needs UNSAT. To keep the bundles in a new directory, use
`python3 -B compiler/tests/verify_examples.py --out target/example-proofs`
after building the compiler. Use a fresh output path for each run.
`RATTLE` can name a different compiler executable.
The [release inventory check](../verification.md#check-the-reviewed-example-inventory)
also binds the ten module hashes and the method guarantees to a reviewed
record. It catches a lost promise even if both builds lost it and the
total counts stayed equal. The [reader test](../../release/tests/linked_replay.py)
uses temporary copies of real linked outputs to check eight changes.

```sh
cargo test --locked --test proof_scenarios --test proof_review --test linked -- --test-threads=1
cargo test --locked --test typed -- proof_library
cargo test --locked --lib -- linked:: token::tests
```

- [Example scenarios](proof_scenarios.rs) check both optimization targets,
  121 exported entries across five contracts and negative cases with a
  specific expected reason. A parse failure cannot satisfy a semantic test.
- [Language checks](typed/proof_library.rs) separate existential cases,
  first failures, alias-aware bounds, conditional replies, lifetime changes
  and contract-wide preservation. A newly added writer must preserve the
  invariant even outside its local success promise.
- [Review tests](proof_review.rs) exercise the [three example files](../../examples/proof-review/),
  old versus new domains, incomplete or altered evidence and case replay.
- [Linked CLI tests](linked.rs) verify the source and CPU bindings.
  [Transition controls](internal/linked.rs) change a target, an
  authorization child, an event schema and a retained share debit.
  [Profile tests](internal/token_profile.rs) check event and positive-case
  requirements separately from the implementation's own promises.

The full coverage gates are separate from the number of rules or examples
proved. Run the [coverage command](#compiler-coverage) after batching the
changes. A successful CLI test invokes the actual upstream prover on a
supported local host.

## Reusable conditions

The [condition tests](typed/conditions.rs) expand the two `read_count`
bindings in the [counter](../../examples/verified-counter/counter.rt).
They compare Wasm byte for byte, compare the Rattle proof inputs and
check both sets of rules against the Wasm. A broken return value must yield the
same counterexample. Other cases cover parameter scope, frame conflicts,
signer identity and call numbering. The [build tests](typed_build.rs)
replay saved proofs and check the two source locations on rejection.
The [guide tests](guides.rs) compare the printed reports with the excerpts
for `get` and `increment`. They also run the [rewards tutorial](../soroban.md#combine-shared-rules-with-a-local-guarantee)
and check that a smaller bonus marks only the local postcondition as broken.

Run `cargo test --locked --test typed typed::conditions` for the focused
front-end and Wasm checks. Run `cargo test --locked --test typed_build group`
after `make compiler` to include the local Rattle prover and replay.

## Per-function verification

Run `rattle-soroban verify examples/verified-counter/counter.rt --function get`
to check the getter and its shared rules. [Guide tests](guides.rs) check
the reported source lines. For a full contract, leave off `--function`.

## Replay the stored counterexample queries

A verified build with `--smt-dir` saves a specification and the solver
queries. The [replay script](replay_proofs.py) requires an intact bundle and
the Z3 CLI. Follow the [replay instructions](../verification.md#inspect-and-replay-evidence)
for a single contract or the linked scenario.

## Compiler coverage

Install `cargo-llvm-cov` and the `llvm-tools-preview` rustup component.
`make coverage` checks all compiler lines and functions. The release
workflow also tests the packaged Linux and macOS binaries. Both must
reproduce each module from its Rattle source, validate it against the
saved specification and reject a modified module.
