# Verified counter

[counter.rt](counter.rt) exports `get()` and `increment()`. The first call
to `get()` on empty storage returns zero. Each successful increment stores
and returns the new value. Anyone can increment the counter.

## Build and test

Follow the [compiler setup](../../README.md#build-the-compiler), including
the native Z3 library. Use Make and Node.js for the local checks.
From `examples/verified-counter/` run

```sh
make build
stellar contract info interface --wasm out/counter.wasm
make test
```

`make build` invokes the compiler with `--verify --smt-dir out/proof`.
The compiler checks the inline clauses on the optimized Wasm before writing
`out/counter.wasm`. Both functions should report `UNSAT`, meaning Z3 found
no input that violates the specified behavior under the
[verification model](../../README.md#inline-specifications). To use an
installed compiler, run `make build RATTLE=rattle-soroban`.

`make test` runs the [Wasm execution test](test.mjs) in Node.js using mock
storage, then checks the [saved deployment and six deliberately altered
modules](testnet/tests.rs). These commands work without network access
once the toolchain and dependencies are installed.

## What the counter proves

| Initial `count` | `get()` | `increment()` |
| --- | --- | --- |
| Absent | Returns 0 | Stores and returns 1 |
| Any `u32` below 4,294,967,295 | Returns that value | Stores and returns exactly one more |
| 4,294,967,295 | Returns the maximum | Traps before writing |
| Present with a non-u32 encoding | Traps | Traps before writing |

Every successful increment writes once. Reads never write. Every modeled
access must target the `count` symbol in instance storage. These properties
compose across successful calls because the written result is a valid u32.

`requires` defines when `increment` must succeed. `traps_if` covers the
maximum value. The `ensures` clauses relate the return value and final
storage to `old(count)`. The [handwritten specification](testnet/properties.rs)
also checks the exact write count and malformed initial values. Both checks
use the compiler's symbolic Wasm executor.

To try a failing proof, change `count + 1` to `count + 2` in the function
body of a copy. Leave the inline properties unchanged. Building that copy
should reject the increment and print a counterexample.

## Replay the deployment

After `make build`, recheck the saved Testnet module against the exported
inline properties without rebuilding it.

```sh
../../target/debug/rattle-soroban verify out/proof/spec.json testnet/counter.wasm
```

To also check the deployment hash and the handwritten transition rules,
run the [Rust replay tool](testnet/replay.rs) through Make.

```sh
make replay
make live
```

`make replay` rebuilds the project, compares the verified bytes with the
saved Wasm and receipt, and runs the handwritten proof. Its SMT-LIB queries
go to `out/deployment-proof/`, separate from the inline queries in
`out/proof/`.

`make live` adds a fresh read-only fetch from Stellar Testnet by contract ID.
It requires network access and uses no signing key. Use `make replay` if
the network resets or the instance is archived.

[Open the deployed instance in Stellar Lab](https://lab.stellar.org/r/testnet/contract/CBUCXXMWZVJCIZ4WKMOSW4ZZKBJ3SIZRGCOASQ2Y4IKUXUZGHIPCEOXV).
The table records the sequence observed on December 19, 2026. Later calls
can change the value.

| Testnet transaction | Ledger | Result |
| --- | ---: | --- |
| [Upload](https://stellar.expert/explorer/testnet/tx/017b1484e08efb881e3378568906aa1aef562c99ced8d4e254de3ebb043a1070) | 6336784 | 483 bytes |
| [Deploy](https://stellar.expert/explorer/testnet/tx/1ccd5b173dc54c42148ee95f4be6d19d52733ca05f2eda9a39cd30694475cab6) | 6336785 | Empty instance storage, `get()` returned 0 |
| [First increment](https://stellar.expert/explorer/testnet/tx/cfc9acc882edb375d76ddfdf546d3bcf7397a3844bb8f620e4740e00e035a6f9) | 6336792 | Returned and stored 1 |
| [Second increment](https://stellar.expert/explorer/testnet/tx/7510a4432527bef71a5da0566f61667450b9582c4938448210c4871d874a0518) | 6336795 | Returned and stored 2 |

The [receipt](testnet/receipt.json) records selected transaction metadata.
The [saved Wasm](testnet/counter.wasm) was fetched by contract ID. Its SHA-256
is `20dbace039a214bde21c783b8b1b849b90aff8c721806d0877fa3a8f5a8dd255`.

The source hash in the receipt refers to the [original source at deployment](https://github.com/fazzatti/rattle-soroban/blob/125e6f12fcc2efa363206687c3970745ccb0a993/examples/counter.rt).
The current source includes inline properties and reproduces the exact
deployed Wasm with the [tested toolchain](../../README.md#build-the-compiler).
