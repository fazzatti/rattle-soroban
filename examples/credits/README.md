# Workshop credits

[`credits.rt`](credits.rt) implements all ten methods of
`soroban_sdk::token::TokenInterface`. Registration creates 100 indivisible
credits for one holder.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build credits.rt --smt-dir "$work/credits" -o "$work/credits.wasm"
rattle-soroban verify "$work/credits/spec.json" "$work/credits.wasm"
```

## Follow an allowance

The following calls share a single initial balance and one allowance.
Amounts are in whole credits.

| Operation at ledger 100 | Alice | Bob | Helper can still spend |
| --- | ---: | ---: | ---: |
| Register with Alice as the initial holder | 100 | 0 | 0 |
| Alice transfers 15 to Bob | 85 | 15 | 0 |
| Alice authorizes 25 through ledger 101 | 85 | 15 | 25 |
| Helper sends 10 from Alice to Bob | 75 | 25 | 15 |
| Helper burns 5 from Alice | 70 | 25 | 10 |
| Bob burns 2 | 70 | 23 | 10 |

At ledger 101 a request for 11 fails and leaves 10 available. At ledger
102 the allowance is zero.

## Rules, storage and callers

`requires_auth` binds approval, direct transfer and direct burn to the
holder. Delegated transfers and burns require the spender. `reads` and
`modifies` enumerate the persistent keys. `ensures` checks per-call
balance changes, transfer conservation and allowance debits. `traps_if`
covers negative amounts, insufficient balances and invalid grants.
`emits` specifies each event's fields. These are Rattle proof clauses.

Balances use `Balance(Address)`. Allowance and expiry are separate
`Limit((owner, spender))` and `Expiry((owner, spender))` records. Expiry
uses the ledger sequence and leaves the old records in place. Revocation
sets the amount to zero. A self-transfer checks the balance, preserves it
and consumes any delegated allowance. Muxed destinations share the base
address's balance. The transfer event includes `to_muxed_id` only when
present. Approval emits a two-element vector. A delegated transfer and a
burn each emit a single amount.

A negative amount returns contract error 1, insufficient balance 2,
expired permission 3 and insufficient allowance 4. Failed calls roll
back writes and events. This is an isolated teaching contract. It has no
upgrade path, storage renewal policy, administrator or recovery feature.
Use fresh local state. Its keys and event formats are part of its API.
Keep real assets out of the example.
