# Call a local rates contract

The [SDK guest](lib.rs) pins a small [rates contract](../modules/lib.rs).
The [Rattle guest](contract.rt) imports the same bytes and adds proof
clauses. Build it from the repository root.

```sh
rattle-soroban build compiler/tests/parity/files/contract.rt
```

The [paired host test](../tests/files.rs) registers the pinned module in
each host and calls `lookup(target, 8)`. It expects `local = 8` and
`remote = 13`. A maximum input saturates both values at `u32::MAX`.
`args(42)` returns a one-element vector and `code()` returns the 1,036
bytes plus `true`. No operation writes contract storage. The caller must
choose the target address. The digest pins build input and cannot establish
what code runs at an address.

## Rebuild the fixture

`rates.wasm` came from the repository's Rust `reference-modules` package
with Stellar CLI 30.1.0, Rust 1.96.0 and the locked profile. To reproduce
and compare it without changing the fixture, run from the repository root.

```sh
RUSTUP_TOOLCHAIN=1.96.0 stellar contract build --locked --optimize=true \
  --manifest-path compiler/tests/parity/Cargo.toml --package reference-modules \
  --out-dir target/rates-check
shasum -a 256 target/rates-check/reference_modules.wasm
cmp target/rates-check/reference_modules.wasm compiler/tests/parity/files/rates.wasm
```

Expect `a1423e75eff8f2ab5c019b660427fb111ed91d6e39329c86edea56290c1d0086`.
The Wasm includes build metadata. Review any compiler, SDK or contract
change before updating the fixture and both guests' digests. The fixture
is included as a build input so neither compiler needs the other to
build or test its import. Run [the complete comparison](../) to check the
generated client, argument builder and embedded bytes.
