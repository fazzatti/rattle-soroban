# Hello World

[hello.rt](hello.rt) exports `hello() -> &str`. It returns `Hello, World!`
without reading or writing contract storage.

## Run locally

Follow the [compiler setup](../../README.md#build-the-compiler), including
the native Z3 library. This string example skips proof generation.
The commands below also require Make and Node.js.

From `examples/hello-world/` run

```sh
make build
stellar contract info interface --wasm out/hello.wasm
make test
```

`make build` compiles [hello.rt](hello.rt) to `out/hello.wasm` using the
compiler in this checkout. To use an installed binary instead, run
`make build RATTLE=rattle-soroban`.

`make test` builds the module, loads it in Node.js and calls `hello()`.
The [mock host](test.mjs) reads the UTF-8 bytes from Wasm memory and checks
the returned string. A successful run prints

```text
Hello, World!
```

The compiler currently supports formal verification for `u32` returns only.
See the [verified counter](../verified-counter/README.md) for inline properties.
