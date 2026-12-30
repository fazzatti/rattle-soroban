# Hello world

[`hello.rt`](hello.rt) returns `"Hello, World!"`. Its `reads {}` rule
rejects any storage access in the method.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build hello.rt --smt-dir "$work/hello" -o "$work/hello.wasm"
rattle-soroban verify "$work/hello/spec.json" "$work/hello.wasm"
```

## Deploy to Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first.

```sh
id=$(bash deploy.sh alice)
stellar contract invoke --network testnet --source alice --id "$id" --send=no -- hello
```
