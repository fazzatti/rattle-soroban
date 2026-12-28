# Timed pickup

Alice wants to leave 30 units for Bob. He can collect before timestamp
1010. If he misses that deadline, Alice can take the funds back. The
[pickup contract](pickup.rt) exercises that policy with a Stellar Asset
Contract in two local hosts. No account credentials or network calls
are needed once the tools and dependencies are installed.

## Run locally

Follow [the build instructions](../../compiler/README.md#build-the-compiler).
Use the SDK test toolchain from the [comparison guide](../../compiler/tests/parity/).
From the repository root, run these commands.

```sh
cd examples/pickup
make demo
make replay
```

The demo builds `out/pickup.wasm` with both verifiers. It verifies
the file is byte-for-byte the guest used by the host test and runs the
same scenario through [the Rust SDK implementation](../../compiler/tests/host/guest/pickup/src/lib.rs).
Replay checks the saved specification against those exact bytes.
For an interface listing, run `make inspect` after
the build. None of these commands submits a transaction.

## Follow the transfers

The demo starts with 100,000 token units for the sender and zero for
the beneficiary. Amounts are in the token's smallest unit. Read the
[SDK client calls](../../compiler/tests/host/tests/native/mod.rs) alongside
the [contract](pickup.rt). Each row shows balances after a call.

| Ledger timestamp | Action | Sender | In custody | Beneficiary |
| --- | --- | ---: | ---: | ---: |
| 1000 | Fund id 1 for 30 and id 2 for 20, both due at 1010 | 99,950 | 50 | 0 |
| 1009 | Try an early refund of id 1 | 99,950 | 50 | 0 |
| 1009 | The beneficiary claims id 1 | 99,950 | 20 | 30 |
| 1010 | Try to claim id 2 at the cutoff | 99,950 | 20 | 30 |
| 1010 | The sender receives the refund for id 2 | 99,970 | 0 | 30 |

Both runs print `held 50, claimed 30 at 1009, refunded 20 at 1010`.
Neither id can be settled or funded again by that sender.

## What the caller signs

- The constructor fixes the trusted token in the instance under `Token`.
  The caller cannot substitute a different asset when claiming.
- `fund(sender, id, beneficiary, amount, deadline)` requires the sender's
  authorization, including the token transfer into custody. It rejects
  nonpositive amounts, deadlines in the past or present, equal parties
  and use of the custody address as a party.
- `release(sender, id, false)` requires the stored beneficiary before
  the deadline. With `true` the sender must authorize at or after it.
  The caller never chooses an arbitrary recipient. The outgoing transfer
  is made by the contract that holds the funds.
- `receipt(sender, id)` reads a persistent `Holds((sender, id))` record.
  It retains amount, beneficiary, deadline and closed status. Two senders
  can use the same numeric id. A settled receipt stays on the ledger to
  prevent reuse. `Funded` and `Released` record the asset movements.

## Verification and limits

The Rattle clauses constrain the signer, storage keys, timing, exact direct
token calls, events and retained fields. A [negative test](../../compiler/tests/example_rules.rs)
changes the signer, payout address, deadline comparison, status update
and event amount one at a time. Each change must invalidate a proof.
The [paired host tests](../../compiler/tests/parity/tests/apps/pickup.rs)
also freeze a beneficiary on a local asset. The rejected token transfer
rolls back the tentative close. After authorization is restored the same
claim succeeds. Run `SDK_TOOLCHAIN=1.96.0 make test-parity` from the
repository root for those comparisons, including the mechanical migration.

This example assumes the token transfers the exact amount or fails.
The direct-call proof cannot prove the other contract's implementation,
issuer behavior or availability. The local demo records authorization
and advances the ledger clock for testing. A real application must obtain
signatures, fund rent and plan for archived records, frozen balances and
asset policy changes. This example has no deployment script.
