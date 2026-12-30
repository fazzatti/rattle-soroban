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
work=$(mktemp -d)
rattle-soroban build counter.rt --smt-dir "$work/proof" -o "$work/counter.wasm"
```

Look for `All functions verified.` The compiler checks the constructor and
four methods, then writes `counter.wasm` and the `proof/` directory under
`$work`. Keep this shell open to use the files again. No account or
deployment is needed.

### Check just the increment

Select a single entry point when working on its implementation.

```sh
stellar rattle verify --function increment
```

The plugin finds `counter.rt`. Expect seven checks, from the storage read
limit to the final stored value. The last line says `Verification complete
for increment.` This check leaves the saved files unchanged. The [compiler guide](../../compiler/README.md#verify-one-function)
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

## Deploy to Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first.
The deployment sets `alice` as the owner.

```sh
id=$(bash deploy.sh alice)
stellar contract invoke --network testnet --source alice --id "$id" --send=no -- get
stellar contract invoke --network testnet --source alice --id "$id" --send=yes -- increment
stellar contract invoke --network testnet --source alice --id "$id" --send=yes -- restricted_increment
stellar contract invoke --network testnet --source alice --id "$id" --send=no -- restricted_get
```

Both counts start at zero. The two submitted calls each increment one count.
Only the owner may sign `restricted_increment`.

## Recheck the Wasm

```sh
rattle-soroban verify "$work/proof/spec.json" "$work/counter.wasm"
```

[Replay](../../compiler/README.md#proof-files) checks the saved Wasm.
Repeat the verified build to check the source again.
