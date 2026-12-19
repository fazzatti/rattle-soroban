# Rattle Soroban examples

Run each guide's commands from its example directory. All three guides
start with contracts you can build locally. Only the first two use Testnet.

| Example | What you'll try | Commands |
| --- | --- | --- |
| [Hello World](hello-world/README.md) | Call a function that returns a string and check the greeting. | `make hello` |
| [Verified counter](verified-counter/README.md) | Compare a public counter with an owner-authorized one that emits an event. | `make get`, `make increment`, `make restricted_get`, `make restricted_increment` |
| [Verification failures](verification-failures/README.md) | Build the same broken contract with and without verification. | `make build` (expected failure), `make build-unverified` |

## Requirements

Local builds and inspection use the following tools.

- **Rust and Cargo** with the `wasm32v1-none` target.
- **Stellar CLI** on your `PATH` with contract optimization and interface
  inspection support.
- **Native Z3** with development files and **`pkg-config`**. The compiler
  links to Z3 even when you use `--unverified`.
- **Make** to run the commands in each guide.

Follow the [compiler setup](../compiler/README.md#build-the-compiler) from
the repository root. The Makefiles use Cargo to run the compiler in this
checkout. The first build may need network access to download dependencies.

For Testnet, you also need **Bash** and network access to Stellar Testnet RPC
and Friendbot. The Stellar CLI must be able to store a local signing identity
and support constructor arguments, `stellar contract deploy --optimize=false`
and `stellar contract invoke --send`. Use Testnet identities only.

## Build and inspect locally

In Hello World or the verified counter, run the following commands. Neither
submits a transaction.

```sh
make build
make inspect
```

`make build` writes the Wasm to `out/`. `make inspect` reads that file and
prints its contract interface. Use `make build VERBOSE=1` for the Wasm hash
and any available verification details.

The compiler verifies by default. In the counter, run `make build-unverified`
to skip proofs and save a separate Wasm under `out/unverified/`. Use
`make inspect-unverified` to inspect that file. In Hello World, both build
commands skip verification because the verifier cannot check string results.

To see a rejected proof, start in `verification-failures/` and run `make build`.
The [walkthrough](verification-failures/README.md) explains the counterexample
and how to compile the same file with verification disabled.

## Deploy to Testnet

Run this in `hello-world/` or `verified-counter/`.

```sh
make deploy
```

The [deployment script](testnet.sh) uses `rattle-hello` for Hello World and
`rattle-counter` for the verified counter. If the identity is missing, the
Stellar CLI creates it and requests Testnet funds. If it already exists,
the script reuses it and skips funding.

Each deployment builds a fresh contract, prints a Stellar Lab link and saves
the public ID in `out/contract-id.txt`. Deploy once, then use the method
commands in the table above. Running `make deploy` again switches that
example to a new instance.

`make get` and `make restricted_get` simulate reads. `make hello`,
`make increment` and `make restricted_increment` each submit one Testnet
transaction. The deployer owns the restricted counter.

If Testnet resets, fund the existing identity with
`stellar keys fund <identity> --network testnet`, replacing `<identity>`
with the name above, then run `make deploy` again.
