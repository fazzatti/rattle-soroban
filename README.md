# Rattle Soroban

Compile a small Rust dialect of Rattle (`.rt`) to Soroban Wasm. Write
properties next to the code and check the **optimized bytes** before the
compiler writes the output. The checker uses symbolic execution and Z3.
This prototype is independent of upstream Rattle and AnTT.

## Try a verified build

The tested toolchain is Rust 1.96.0, Stellar CLI 26.1.0 with optimization
support, wasm-tools 1.257.1, Python 3.13 and Z3 4.15.4. Use the checked-in
Cargo lockfiles. From the project root run

```sh
rustup target add wasm32v1-none
python3 -m venv .venv
.venv/bin/python -m pip install -r proof/requirements.txt
cargo run --locked -- build examples/verified_counter.rt --verify --smt-dir out/add-proof
stellar contract info interface --wasm out/verified_counter.wasm
```

The [parameterized counter](examples/verified_counter.rt) exposes `get()`
and the following operation.

```rust
#[contract]
pub fn add(amount: u32) -> u32
    requires { count + amount <= u32::MAX }
    traps_if { count + amount > u32::MAX }
    ensures { result ≡ old(count) + amount }
    ensures { count ≡ result }
{
    let count = storage::get_or_default("count", 0);
    let next = count + amount;
    storage::set("count", next);
    next
}
```

The checker looks for a counterexample over all possible argument words
and initial slot values. `UNSAT` means none exists under the model below.
The example passes for three symbolic paths through `get` and six through
`add`. The [score example](examples/score.rt) uses the same checker with
two arguments and a different key. Both are local examples. The deployed
contract is the separate [increment counter](#testnet-counter).

To see a failure, change `let next = count + amount;` to
`let next = count + 1;` in a copy and build it. A counterexample is

```text
REJECT: add: counterexample (amount=0), before {count=absent}, result=1, after {count=1}, writes=1
  line 14: ensures { result == old(count) + amount }
No Wasm written.
```

The build exits unsuccessfully and preserves any previous output. Use the
exit status to decide whether to deploy. A pre-existing file may be stale.

### CLI and replay

```text
rattle-soroban build <file.rt> [--verify] [--smt-dir <dir>] [-o <file.wasm>]
```

- The output defaults to `out/<stem>.wasm`. An inline clause, `--verify`
  or `--smt-dir` enables verification for **every** exported function.
  Each must return `u32` and have at least one `ensures` clause.
- The checker is embedded in the Rust binary. It runs with `RATTLE_PYTHON`
  when set, then defaults to the build checkout's `.venv/bin/python`
  if available, otherwise `python3`. The interpreter needs the pinned
  `z3-solver` package. Both `stellar` and `wasm-tools` must be on PATH.
- `--smt-dir` exports a parsed `spec.json` and one SMT-LIB violation query
  per function after the checks pass. Use a separate directory per module.
  Check that the manifest represents the intended source properties.
  Running Z3 alone replays a query. Rechecking the Wasm also validates the
  interface, regenerates obligations and checks that the domains are reachable.

```sh
.venv/bin/python proof/inline.py out/add-proof/spec.json out/verified_counter.wasm
.venv/bin/z3 out/add-proof/add.smt2
cargo run --locked -- build examples/score.rt --verify -o out/score.wasm
```

### Contract semantics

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

## Testnet counter

[Open the deployed instance in Stellar Lab](https://lab.stellar.org/r/testnet/contract/CBUCXXMWZVJCIZ4WKMOSW4ZZKBJ3SIZRGCOASQ2Y4IKUXUZGHIPCEOXV).
Anyone can call `increment`. The table records the observed sequence on
December 19, 2026. Later calls can change the value.

| Testnet transaction | Ledger | Result |
| --- | ---: | --- |
| [Upload](https://stellar.expert/explorer/testnet/tx/017b1484e08efb881e3378568906aa1aef562c99ced8d4e254de3ebb043a1070) | 6336784 | 483 bytes |
| [Deploy](https://stellar.expert/explorer/testnet/tx/1ccd5b173dc54c42148ee95f4be6d19d52733ca05f2eda9a39cd30694475cab6) | 6336785 | Empty instance storage, `get()` returned 0 |
| [First increment](https://stellar.expert/explorer/testnet/tx/cfc9acc882edb375d76ddfdf546d3bcf7397a3844bb8f620e4740e00e035a6f9) | 6336792 | Returned and stored 1 |
| [Second increment](https://stellar.expert/explorer/testnet/tx/7510a4432527bef71a5da0566f61667450b9582c4938448210c4871d874a0518) | 6336795 | Returned and stored 2 |

The [receipt](testnet/receipt.json) records selected transaction metadata.
The [saved Wasm](testnet/counter.wasm) was fetched by contract ID. Its SHA-256
is `20dbace039a214bde21c783b8b1b849b90aff8c721806d0877fa3a8f5a8dd255`.
The network can archive the instance or reset. The fixture allows offline
verification after that happens.

### Reproduce the deployed artifact

```sh
.venv/bin/python proof/replay.py --live
```

The replay checks the original [source](examples/counter.rt) and fixture
digests in the receipt, rebuilds the original contract and separately
compiles its [inline specification](examples/counter_spec.rt) with
`--verify`. Both builds must match the saved 483 bytes. The optional
`--live` fetch compares them with the current Testnet contract by ID.
It needs no signing key. Omit that flag after a Testnet reset.

Replay also checks the [handwritten counter specification](proof/counter.py),
including exact write counts, independently of the inline clauses. Both use
the same Wasm interpreter. Queries go to `out/proof/` and
`out/counter-spec-proof/`. With just Python, Z3 and wasm-tools you can run
`.venv/bin/python proof/counter.py testnet/counter.wasm` against the fixture.

For one invocation, the checker considers an arbitrary presence bit and
all 64 bits of the slot's initial Soroban value. No initial count is assumed.
It verifies every branch of the actual Wasm functions.

| Initial `count` | `get()` | `increment()` |
| --- | --- | --- |
| Absent | Returns 0 | Stores and returns 1 |
| Any `u32` below 4,294,967,295 | Returns that value | Stores and returns exactly one more |
| 4,294,967,295 | Returns the maximum | Traps before writing |
| Present with a non-u32 encoding | Traps | Traps before writing |

Every successful increment writes once. Reads never write. Every modeled
access must target the `count` symbol in instance storage. These properties
compose across successful calls because the written result is a valid u32.

## Implementation and limits

The compiler accepts `#![dialect(Rust)]` and `#[contract]` functions with
up to 32 named `u32` parameters. A function returns a `u32` expression
using constants, immutable locals, checked addition, parentheses and instance
storage, or a string literal of up to 1024 UTF-8 bytes. Storage keys use
one to nine ASCII letters, digits or underscores. Keys named in clauses must
also be identifiers. String functions support unverified builds only.

```sh
cargo run --locked -- build examples/hello.rt -o out/hello.wasm
cargo run --locked -- build examples/counter.rt -o out/counter.wasm
```

[Parsing](src/compiler.rs) produces typed stack operations.
[Code generation](src/object.rs) emits a relocatable WebAssembly object,
including host imports, environment metadata and XDR interface entries.
A minimal [Cargo target](link/) lets `stellar contract build --optimize`
link and optimize it. All exported function bodies come from the object.

The [clause parser](src/spec.rs) supplies the [checker](proof/inline.py)
with names, signatures and properties. The [decoder](proof/wasm.py)
validates the optimized bytes with wasm-tools and checks the interface.
The [symbolic executor](proof/machine.py) handles a loop-free instruction
subset and three instance-storage host calls. Unsupported instructions,
unmodeled imports, more than 4096 symbolic paths, solver timeouts and unknown
results fail the build. No code path deploys a contract.

The proof concerns the specific Wasm under the supplied specification.
It trusts the specification translation, validator, decoder, symbolic
execution rules, Z3 and the
[modeled Soroban host operations](https://github.com/stellar/rs-soroban-env/blob/a522edd7e2a742a2e268cfa37308a9aa1d49d505/soroban-env-common/env.json).
It assumes available ledger state, sufficient budget and correct host
execution. TTL, fees, transaction scheduling, host correctness and general
compiler correctness are outside the model.

## Regression checks

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
.venv/bin/python -m unittest discover -s tests -v
```

The tests run Wasm in Node.js (tested with 22.11.0) using mock ledger
imports. They check positive examples and require rejection of defective
contracts, contradictory clauses, missing verification tools and changes
to the optimized bytes alone, including an overflow guard mutation.
