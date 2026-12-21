# Verified counter

[`counter.rt`](counter.rt) stores two independent counts. Anyone can read
both. Anyone can increment `count`, but only the owner can increment `guarded`.

`#[contract]` names the contract. The public functions in `#[contractimpl]`
are its entry points. Soroban supplies `env: Env` when you invoke a method.
The caller supplies only the remaining arguments.

## Build and verify

Start at the repository root with the [local build requirements](../README.md#requirements)
in place. Run the remaining commands from this example directory.

```sh
cd examples/verified-counter
make build
```

Look for `All functions verified.` The compiler checks the constructor and
four methods, then writes `out/counter.wasm`. It saves the proof inputs in
`out/proof/`. No account or deployment is needed.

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
