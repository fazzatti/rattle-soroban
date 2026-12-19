# Verified counter

The [contract](counter.rt) keeps two independent counts. Anyone can change
`count`. Only the owner can authorize changes to `guarded`. Both are public
to read.

Check the [requirements](../README.md#requirements) and run these commands
from `examples/verified-counter/`. Both counters start at zero on a fresh
deployment.

```sh
make deploy
make restricted_get        # 0
make restricted_increment  # 1, emits Increment with data 1
make restricted_get        # 1
make get                   # 0, the public count is independent
make increment             # 1
```

`make deploy` builds and verifies the contract, then passes the public address
of `rattle-counter` to `__constructor`. The [script](testnet.sh) saves the
new contract ID in `out/contract-id.txt`. Each increment submits a Testnet
transaction. Both getters simulate reads.

## What the restricted increment proves

| Clause | Runtime behavior checked against the optimized Wasm |
| --- | --- |
| `requires_auth { owner }` | `auth::require("owner")` requests authorization from the address stored at deployment before any write or event. The caller cannot supply a replacement address. |
| `reads { owner, guarded }` | The function may read the owner address for authorization and the current guarded count. |
| `modifies { guarded }` | The function may write only the `guarded` instance key. The public count and owner stay unchanged. |
| `emits { Increment(result) }` | Each successful call publishes one `Increment` event with the new `u32` count as its data. |

The [verification model](../../compiler/README.md#soroban-effects) assumes
Soroban enforces authorization. Both counters start at zero when absent.
Each successful increment stores and returns exactly one more. At
`u32::MAX`, the call traps before writing or publishing. The restricted
getter declares `reads { guarded }`. It can look up only `guarded`.
Neither getter declares `modifies`, so the verifier rejects any storage write.

## Local verification

- `make build` writes `out/counter.wasm` and the five proof queries plus
  `spec.json` in `out/proof/`. Use `make build VERBOSE=1` for solver details.
- `make inspect` prints the constructor and four methods.
- `make build-unverified` passes `--unverified` and writes a separate
  `out/unverified/counter.wasm`. Use `make inspect-unverified` to inspect
  that file. The existing proofs and verified Wasm stay in place.
- `make deploy` always runs `make build` first and uses the verified `out/counter.wasm`.

To replay the proof locally after `make build`, use the compiler directly.

```sh
../../target/debug/rattle-soroban verify out/proof/spec.json out/counter.wasm
```

## Try a failing proof

Open [Verification failures](../verification-failures/README.md) to try the
wrong increment, a missing authorization check or an undeclared read without
editing this contract. The same source builds with `--unverified`.
