# Verified counter

[`counter.rt`](counter.rt) stores two independent counts. Anyone can read
both. Anyone can increment `count`, but only the owner can increment `guarded`.

`#[contract]` names the contract. The public functions in `#[contractimpl]`
are its entry points. Soroban supplies `env: Env` when you invoke a method.
The caller supplies only the remaining arguments.

## Build and verify

[Install compiler 0.2.0 or later](../../README.md#quick-start) to use the
named conditions in this example.
From the repository root, enter the example directory and build the counter.

```sh
cd examples/verified-counter
make build
```

Look for `All functions verified.` The compiler checks the constructor and
four methods, then writes `out/counter.wasm`. It saves the proof inputs in
`out/proof/`. No account or deployment is needed.

### Check just the increment

Select a single entry point when working on its implementation.

```sh
stellar rattle verify --function increment
```

The plugin finds `counter.rt`. Expect seven checks, from the storage read
limit to the final stored value. The last line says `Verification complete
for increment.` This check leaves `out/` alone. The [compiler guide](../../compiler/README.md#verify-one-function)
explains how a proof follows local calls.

In VS Code, click **Verify increment** above the function. For a failure,
open [wrong-increment.rt](../verification-failures/wrong-increment.rt) and
use the same action. The failed return-value rule has a cross beside it.
The remaining dots leave those rules undecided.

### What the restricted increment proves

A missing count starts at zero. On a successful call, `restricted_increment`
stores the previous value plus one and returns the new value. At `u32::MAX`,
the call traps before it can write or emit an event.

| Rule in `counter.rt` | What the verifier checks |
| --- | --- |
| `requires_auth { instance[OWNER].unwrap() }` | The method calls `owner.require_auth()` on the stored address before any write or event. |
| `reads { instance[OWNER], instance[GUARDED] }` | The method can read only the owner and the restricted count. |
| `modifies { instance[GUARDED] }` | Only the restricted count can change. |
| `emits { Increment(result) }` | A successful call emits one `Increment` event carrying the returned value. |

Both getters omit `modifies`, so writing to storage would fail verification.
See [typed specifications](../../compiler/soroban.md#specifications) for the rules
and [verification failures](../verification-failures/README.md) to try a
contract that breaks one.

The storage keys are still the bare symbols `count`, `guarded` and `owner`.
The [upgrade test](../../compiler/tests/host/tests/native/) checks the
previous counter's values, owner authorization and event encoding. The
current interface also describes the existing `Increment` event.

## Reuse conditions

The counter uses inline rules on `increment`. For the getters, the same
two rules apply to different keys. Open [counter.rt](counter.rt) and find
the declaration above the contract.

```rust
conditions read_count(key: Symbol) {
    reads { instance[key] }
    ensures { result == old(instance[key]).unwrap_or(0) }
}
```

1. `reads` limits storage reads to the selected instance entry. It permits
   a method that performs no reads.
2. `ensures` requires the method to return the entry's value from before
   the call. If the entry was missing, it must return zero.
3. The group and both methods omit `modifies`, so neither getter may
   change storage.

Use `apply` in the position where the individual rules would go. In the
first getter, `key` is bound to the constant `COUNT`.

```rust
pub fn get(env: Env) -> u32
    apply { read_count(COUNT) }
{
    env.storage().instance().get(&COUNT).unwrap_or(0)
}
```

`restricted_get` applies `read_count(GUARDED)` and reads `&GUARDED` in
its body. The group parameter belongs to the proof. A caller still invokes
either getter without supplying a key.

### Check both bindings

Run these commands in `examples/verified-counter/`.

```sh
stellar rattle verify --function get
stellar rattle verify --function restricted_get
```

With the standalone compiler, use `rattle-soroban verify counter.rt --function get`
or replace `get` with `restricted_get`. Each report shows two checks. The
heading identifies the actual key and application line. The two checkmarks
refer to the shared declaration.

```text
  ✓ get                   Verified
    read_count(COUNT) applied on line 27
    ✓ L12   reads { instance[key] }
    ✓ L13   ensures { result == old(instance[key]).unwrap_or(0) }
```

If `count` is 7 and `guarded` is 3, `get` must return 7 and
`restricted_get` must return 3. A getter that reads the other key violates
the read limit, even when both values happen to be equal.

### Explore the rules in VS Code

Place the cursor on `conditions read_count` to see both explanations.
On `pub fn increment` you can read all seven inline explanations together.
Move to one rule to isolate its hint. Hover over `apply` for the binding
and press **F12** on `read_count` to jump to its declaration.

Try the [rewards walkthrough](../../compiler/soroban.md#combine-shared-rules-with-a-local-guarantee)
for groups without arguments, typed inputs, literal arguments and a local
postcondition. It includes a change that deliberately fails verification.

## Deploy and invoke on Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first.
`make deploy` runs a verified build, deploys a new instance and passes the
public address of `rattle-counter` to `__constructor` as the owner.

```sh
make deploy
make verify-deployed
```

The [script](testnet.sh) saves the contract ID in `out/contract-id.txt`.
Run these commands in order on the new instance.

| Command | Expected result | Testnet action |
| --- | --- | --- |
| `make get` | `0` | Simulate a public read |
| `make increment` | `1` | Submit a public increment |
| `make restricted_get` | `0` | Simulate a read of the independent count |
| `make restricted_increment` | `1` and an `Increment` event | Submit an owner-authorized increment |
| `make get` | `1` | Confirm the public count stayed at one |

## Recheck the Wasm

To repeat both proof checks from source, run `make build` again. To check
an existing Wasm file against the saved specification, use the compiler
on your `PATH`.

```sh
rattle-soroban verify out/proof/spec.json out/counter.wasm
```

With a source checkout, the same command works with
`../../target/debug/rattle-soroban` in place of `rattle-soroban`.
[Replay](../../compiler/README.md#proof-files) checks the Wasm only.

## Other local commands

| Command | Result |
| --- | --- |
| `make build VERBOSE=1` | Show separate proof diagnostics and the Wasm hash. |
| `make inspect` | Print the interface of `out/counter.wasm` with Stellar CLI. |
| `make build-unverified` | Skip both proofs and write `out/unverified/counter.wasm`. |
| `make inspect-unverified` | Print the interface of the unverified module. |
