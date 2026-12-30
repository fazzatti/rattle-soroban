# Check tickets against a roster

A venue has a sorted list of ticket numbers. A scanner needs to look up
one number and identify the exact list it used. This [read-only
contract](roster.rt) accepts the list as a Soroban `Vec<u32>`. It makes no
ledger writes.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build roster.rt --smt-dir "$work/roster" -o "$work/roster.wasm"
rattle-soroban verify "$work/roster/spec.json" "$work/roster.wasm"
```

The `locate` rule checks that the last-index key runs exactly once.
The `typed` rule requires an existing 32-byte input to survive the generic
conversion unchanged. Admission policy belongs to the caller.

## Read a lookup

For the sorted input `[1, 3, 3, 8, 4294967295]`, `locate` returns six
values. The first three give membership and the first and last matching
indexes. The next two give the result of a binary search. The last one
counts evaluations of the last-index key.

| Ticket | Present | First | Last | Binary hit | Match or insertion index | Evaluations |
| --- | --- | --- | --- | --- | --- | --- |
| 3 | Yes | 1 | 2 | Yes | 1 or 2 | 1 |
| 7 | No | None | None | No | 3 | 1 |
| 8 | Yes | 3 | 3 | Yes | 3 | 1 |

On an empty roster the insertion index is zero. Looking up ticket zero
traps even for an empty list. The private `Ticket` implements
`Borrow<u32>` and checks the number before the SDK starts searching.
Use the first and last indexes to count duplicates. Binary search can
return any matching index and requires sorted input.

## Identify the list

`fingerprint` hashes the XDR of the complete vector with the SDK’s
SHA-256 operation. It returns exactly 32 bytes. Reordering or repeating
entries changes the serialized input. The generic `pack` helper accepts
the SDK digest or an existing `BytesN<32>` from `typed` through the
same `IntoVal` bound.

The caller supplies the list. Compare the fingerprint against a trusted
copy before using a lookup to admit someone. This example neither
authenticates a publisher nor marks a ticket as used.
