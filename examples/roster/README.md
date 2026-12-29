# Check tickets against a roster

A venue has a sorted list of ticket numbers. A scanner needs to look up
one number and identify the exact list it used. This [read-only
contract](lib.rs) accepts the list as a Soroban `Vec<u32>`. It makes no
ledger writes.

## Try it locally

From the repository root, use the [host test prerequisites](../../compiler/tests/README.md).
The short command runs the native SDK example and the directly compiled
Wasm on a local host.

```sh
RUSTUP_TOOLCHAIN=1.96.0 cargo test --locked --manifest-path compiler/tests/host/Cargo.toml --test values -- roster::
```

For the independent Rust Wasm comparison, run the complete host suite.

```sh
RUSTUP_TOOLCHAIN=1.96.0 RATTLE_STORAGE_ORDER=1 make test-host
```

The [test](../../compiler/tests/host/tests/values/roster.rs) uses the
same file for all three implementations. The [runner](../../compiler/tests/host.sh)
builds the optimized Rust reference with the Stellar CLI and SDK 30.1.0.
The direct compiler uses `compile_unverified`. These are execution tests.
There is no formal claim about a particular venue’s admission policy.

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
