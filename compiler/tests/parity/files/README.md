# Call a local rates contract

[`contract.rt`](contract.rt) imports [`rates.wasm`](rates.wasm) and checks its
digest. The imported module comes from the [Rattle rates implementation](../modules/contract.rt).
This fixture exercises both `contractimport!` and the embedded file path.

## Rebuild the fixture

Run the following from the repository root with the compiler on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build compiler/tests/parity/modules/contract.rt -o "$work/rates.wasm"
cmp "$work/rates.wasm" compiler/tests/parity/files/rates.wasm
rattle-soroban build compiler/tests/parity/files/contract.rt -o "$work/consumer.wasm"
```

Review the API and both pinned digests whenever the producer changes. The
[SDK import test](../../host/tests/qualified_names.rs) also uses this module.
