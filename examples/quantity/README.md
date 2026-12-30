# Stock room quantities

A stock room holds up to 10,000 units. Its existing ledger entry is a
plain `u32`. The [contract](quantity.rt) keeps that format and checks the
capacity whenever it converts between an SDK `Val` and its private
`Quantity(u32)`. No migration or public contract type is needed.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build quantity.rt --smt-dir "$work/quantity" -o "$work/quantity.wasm"
rattle-soroban verify "$work/quantity/spec.json" "$work/quantity.wasm"
```

The `get` rule relates the returned quantity to the stored entry. A
successful `add` must stay within capacity. The rules for `checked_read`
and `pick` identify the ticket written on success. This example has no
authorization policy. The [host tests](../../compiler/tests/host/tests/values/wire/quantity.rs)
exercise malformed entries and the conversion paths.

## What to expect

| Call | Result |
| --- | --- |
| `get()` before any write | `None`. An existing zero returns `Some(0)`. |
| `add(3)`, then `add(4)` | The two storage updates return 3 and 7. |
| `decode(37u32)` and `decode(37i32)` | The named `Quantity::try_from_val` accepts only the unsigned tag and returns `Some(37)` or `None` through the contract. |
| `set(10000u32)`, then `set(10001u32)` | Typed `raw.try_into_val` succeeds, then fails. The second call returns `false` and leaves 10,000 in storage. |
| `encode(37)` | The blanket `into_val` conversion emits a plain `u32`. Both `encode(10001)` and adding one to full stock trap. |
| `fallback(42u32)` | Returns 42 for missing stock. The default is evaluated eagerly, so a malformed default traps even on a hit. |
| `checked_read(8)` | Records ticket 8 and returns the stock count. A missing or invalid entry traps and rolls back the ticket. |

Instance key `1u32` stores the count and `2u32` stores the last successful
ticket. The host test injects malformed old entries directly. A typed
read of an existing invalid value traps, while a valid `set` repairs it.

## Inspect an inventory

`bundle(1, 2)` returns a row of four quantities `[1, 2, 1, 2]` and
a map with tiers `1 → 1` and `2 → 2`. Both contain ordinary unsigned
words. The public methods accept these containers as `Val`, so the same
calls can inspect data written by an earlier contract.

| Call | Result |
| --- | --- |
| `slot(row, 3)` and `entry(tiers, 2)` | Both return `(true, Some(2))`. Absence returns `(true, None)`. A malformed value returns `(false, None)`. |
| `pick(row, tiers, 1, true)` | Reads the requested tier, returns `Some(2)` and records ticket 1. A missing item aborts a required lookup. Passing `false` allows absence. Either mode rolls back the ticket on a bad quantity. |
| `scan(row, tiers, false)` | Returns `(6, 3, 0)` for stock, capacity and rejected entries. A bad key skips its value. Strict mode aborts on the first invalid entry. Each container is limited to 64 entries here. |

## Inspect a nested manifest

`manifest(9)` returns five views, in order. Keep those values as
`slots`, `decisions`, `lots`, `pallets` and `zones`.

| Call | Result |
| --- | --- |
| `availability(slots, 1)` | A stored `None` returns `(true, true, None)`. Missing index 2 returns `(true, false, None)`. A wrong tag or quantity over 10,000 returns `(false, true, None)`. |
| `allocation(decisions, 2)` | The known decline returns `(true, None, Some(7))`. An unrecognized contract error such as 8 returns `(false, None, Some(8))`. |
| `lot(lots, 0)` | Returns `(true, Some((9, 42)))`. A wrong field type fails conversion. A vector with the wrong tuple length traps during SDK unpacking. |
| `layers(pallets, zones, false)` | Checks for the nested vector and map without reading their members. Passing `true` also decodes both quantities and returns `(true, true, Some(18))`. A malformed inner value traps only on that second path. |

The private `Quantity` and `AllocationError` stay out of exported
signatures. The SDK calls `IntoVal` on direct collection members,
`TryIntoVal` on optional values and tuple fields, and requires
`Val: TryFromVal<Env, T>` for the successful payload of `Result<T, E>`.
The two conversion implementations on `Quantity` supply these paths.
