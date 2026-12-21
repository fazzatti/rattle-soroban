# Hello World

[`hello.rt`](hello.rt) returns the exact string `Hello, World!`. Its `reads {}` rule disallows storage reads. It declares no writes or events.

## Verify locally

Follow the [requirements](../README.md#requirements) and run these commands from the repository root.

```sh
cd examples/hello-world
make build
```

Expect `All functions verified.` and `out/hello.wasm`. Run `make inspect` with Stellar CLI to see the public signature.

## Deploy and invoke

Follow the [Testnet setup](../README.md#deploy-to-testnet) first. Stay in `examples/hello-world/`.

```sh
make deploy
make verify-deployed
make hello
```

`make hello` submits a Testnet transaction with the `rattle-hello` identity. The [invocation script](testnet.sh) checks the response and prints `Hello, World!`. Run it again to use the same contract ID.
