# Examples

Each example includes a contract and a Makefile. Start with a local build.
Deployment is optional.

| Example | What to try | Verification |
| --- | --- | --- |
| [Verified counter](verified-counter/README.md) | Increment a public counter and an owner-controlled counter. | All five functions pass. |
| [Verification failures](verification-failures/README.md) | See why a contract that compiles can still violate its rules. | Six contracts fail on purpose. |
| [Hello World](hello-world/README.md) | Deploy a contract and call `hello()` on Testnet. | Skipped for string results. |

## Requirements

| Task | What you need | How to check |
| --- | --- | --- |
| Build locally | Make and a [compiler setup](../README.md#requirements) | Run `make build` in `verified-counter/`. |
| Inspect Wasm | [Stellar CLI](https://developers.stellar.org/docs/tools/cli/install-cli) on your `PATH` | `stellar contract info interface --help` |
| Deploy or invoke | Stellar CLI, Bash and access to Stellar Testnet | `stellar contract deploy --help` and `stellar contract invoke --help` |

The Makefiles prefer `rattle-soroban` on your `PATH`. If you build from
source, run `make compiler` once at the repository root. Make can then run
the compiler through Cargo. The packaged optimizer is private to the compiler.
Install Stellar CLI separately for inspection and Testnet.

## Build locally

Start at the repository root. This example verifies the counter.

```sh
cd examples/verified-counter
make build
```

All example commands below run inside the chosen example directory.

| Command | What it does |
| --- | --- |
| `make build` | Compiles the contract using the verification mode shown above. |
| `make build VERBOSE=1` | Adds the Wasm hash and available proof diagnostics. |
| `make build-unverified` | Compiles the same source without checking its rules. |
| `make inspect` | Shows the interface of the example's Wasm file. |
| `make inspect-unverified` | Shows the counter's separate unverified module. |

## Deploy to Testnet

Run `make deploy` in `verified-counter/` or `hello-world/`. Make builds the
contract, then the [deployment script](testnet.sh) creates a new instance.
It saves the ID in `out/contract-id.txt` and prints a Stellar Lab link.
Deploy again only when you want a fresh instance.

| Example | Stellar CLI identity | Simulate a read | Submit a transaction |
| --- | --- | --- | --- |
| Verified counter | `rattle-counter` | `make get` or `make restricted_get` | `make increment` or `make restricted_increment` |
| Hello World | `rattle-hello` | — | `make hello` |

Use Testnet identities only. If the identity is missing, the script creates
it and requests funds from Friendbot. It reuses an existing identity without
requesting funds.

### After a Testnet reset

Fund the identity for your example, then run `make deploy` again.

| Example | Funding command |
| --- | --- |
| Verified counter | `stellar keys fund rattle-counter --network testnet` |
| Hello World | `stellar keys fund rattle-hello --network testnet` |
