# Hello World

[`hello.rt`](hello.rt) exports one function, `hello()`, which returns
`Hello, World!`. Use this example to try the deploy and invoke commands.

## Build locally

Check the [requirements](../README.md#requirements) and start at the
repository root.

```sh
cd examples/hello-world
make build
```

The compiler writes `out/hello.wasm`. Expect `Verification skipped` because
the verifier currently checks numeric results. The Makefile uses
`--unverified` for this string contract, so `make build-unverified` produces
the same file. Use the [verified counter](../verified-counter/README.md)
to try a checked build.

With Stellar CLI installed, `make inspect` shows the `hello` signature.

## Deploy and invoke

Stay in `examples/hello-world/`. These commands submit Stellar Testnet
transactions using the `rattle-hello` identity.

```sh
make deploy
make hello
```

The [invocation script](testnet.sh) checks that the response matches
the greeting below.

```text
Hello, World!
```

Run `make hello` again to reuse the contract ID in `out/contract-id.txt`.
See [Testnet setup](../README.md#deploy-to-testnet) for identity and funding details.
