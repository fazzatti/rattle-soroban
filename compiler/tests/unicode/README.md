# Unicode comparison

Run `SDK_TOOLCHAIN=1.96.0 make test-unicode` from the checkout root with
Node.js and the pinned Rust toolchain installed. The suite streams all
1,112,064 Unicode scalar values in ascending order. It needs no RPC or
Stellar account.

1. The [generator](generator.rs) derives property runs, simple mappings
   and expansions from Rust's Unicode 17.0.0 tables. It requires byte
   equality with the six [embedded files](../../src/soroban/stdlib/).
   It compares the [compiler lookup](../../src/soroban/unicode.rs) with
   Rust, including all eight property bits, the context class for Greek
   sigma, mapping lengths and unoccupied slots.
2. The compiler builds [five scalar functions](scalars.rt) with
   `--unverified`. Their Wasm has no host imports. The [driver](check.mjs)
   supplies tagged SDK words and compares the returned tag and payload
   with independent Rust outputs. For each scalar it checks property
   bits 0–6 and both mapping lengths. It also checks each mapping at
   indices 0, 1, 2, 3 and `u32::MAX`. An exhausted slot returns `0x110000`.
3. A [separate SDK method](context.rt) builds `" {c}Σ AΣ{c}A"` for
   each scalar `c`. The driver compares the entire lowercase UTF-8 result
   with Rust. A cased, nonignored scalar makes the first sigma final.
   A word boundary makes the second final. An ignored scalar makes neither
   final. The leading space lets the same probe compare property bit 7,
   the Unicode escape flag after the first character of a string. The
   [local byte-object model](bytes.mjs) provides only byte storage and
   access for the context module. All classification and mapping in
   the guest runs in Wasm. The method uses `#[contractimpl]` so the
   final `Bytes::push_back` updates its local buffer. The last byte is
   the escape marker, including when that byte is zero.
4. A pass reports 15,568,896 matching calls, 14 per scalar. For each of
   the six functions, both ends of the surrogate interval, the first value
   above the Unicode maximum and `u32::MAX` must trap, for 24 trap checks.
   The runner removes the temporary generator and both Wasm files.

This is an exhaustive finite comparison for these functions. See the
[solver checks](../compiler_proofs/) for scalar, encoding and buffer
properties over arbitrary input words. The [paired SDK runs](../parity/alphabet/)
also exercise malformed input handling and budgeted execution.

## Guest data layout

The verifier reads the canonical range starts. The compiler derives a
[packed representation](../../src/soroban/stdlib/unicode_packed.rs) once
per requested table. Each [guest lookup](../../src/soroban/backend/unicode.rs)
uses a direct byte load for ASCII and a constant or identity result from
the last transition onward. Between those regions, two byte directories
select a shared list of 16-bit runs. Binary search finds the last run that
starts at or before the input within the selected page.

Each run names a pair of results, one for even code points and one for odd
ones. This encodes alternating case pairs and constant spans alike. For
case mappings a result selects a signed delta or a four-slot expansion.
The guest never allocates a decompression buffer or calls the host to read
the tables.

The generator checks the following sizes including the direct ASCII prefix.
These are data bytes per table before module-level deduplication, excluding
the emitted instructions. The last column bounds binary-search comparisons
on the longest page.

| Table | Original data | Packed data | Longest page in runs | Comparisons |
| --- | ---: | ---: | ---: | ---: |
| Properties | 15,072 | 5,669 | 226 | 8 |
| Sigma | 4,864 | 2,539 | 158 | 8 |
| Uppercase | 13,160 | 2,332 | 78 | 7 |
| Lowercase | 10,520 | 1,307 | 51 | 6 |

In addition to the Wasm comparisons, the generator decodes these bytes
with Rust slices and checks all ten results per code point against the
canonical lookup. This adds 11,141,120 checks, including the surrogate
interval where the guest itself must trap before consulting the tables.

## Refresh the tables

For an intentional Unicode update, review the [license](../../src/soroban/stdlib/Unicode-3.0.txt)
and change the version assertion together with the toolchain. Build the
generator once with the old tables available.

```sh
rustc +1.96.0 --edition 2021 --cfg 'feature="compiler"' -O compiler/tests/unicode/generator.rs -o target/unicode-generator
target/unicode-generator compiler/src/soroban/stdlib --write
SDK_TOOLCHAIN=1.96.0 make test-unicode
```

The final command rebuilds the lookup with the new files embedded. Review
the packed table limits, sizes and longest pages with the generated
changes and paired guest results before release.
