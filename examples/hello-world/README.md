# Hello World

Check the [example requirements](../README.md#requirements), then run
these commands from `examples/hello-world/` on Stellar Testnet.

```sh
make deploy
make hello
```

`make deploy` builds [hello.rt](hello.rt), deploys a fresh instance and
saves its ID in `out/contract-id.txt`. The [script](testnet.sh) uses the CLI
identity `rattle-hello` and creates and funds it if missing.

`make hello` submits one call to `hello()` on the saved instance. It checks
the result and prints `Hello, World!`.

## Local tools

- `make build` and `make build-unverified` both write `out/hello.wasm` without deploying.
- `make inspect` shows the contract interface in the existing Wasm.

The verifier supports `u32` results only. Hello World returns a string, so
the Makefile passes `--unverified -o out/hello.wasm` explicitly. The message
`Verification skipped` is expected, including during `make deploy`.
See the [verified counter](../verified-counter/README.md) for inline proofs.
