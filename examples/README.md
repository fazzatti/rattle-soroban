# Examples

Start with a local proof. The same Makefile can deploy the verified Wasm to Stellar Testnet and call the contract.

Each example defines a contract struct, uses `#[contractimpl]` for its
methods and takes `Env` where it needs a host service. The
[language guide](../compiler/soroban.md#read-a-contract) walks through the
syntax and shows how Rattle rules fit into a method.

| Example | What you can try |
| --- | --- |
| [Hello World](hello-world/) | Prove the exact string a function returns. |
| [Verified counter](verified-counter/) | [Share two rules between getters](verified-counter/README.md#reuse-conditions), then compare public and owner-only writes and check the event. |
| [Membership](membership/) | Grant access until a ledger deadline and revoke it early. |
| [Invoices](invoice/) | Pay a merchant once in Testnet XLM or cancel an open invoice. |
| [Real-world asset (RWA)](rwa/) | Issue participation units, enforce eligibility in a second contract and freeze transfers. |
| [Vault](vault/) | Exchange Testnet XLM for shares, delegate transfers and redeem shares. |
| [Collectible](collectible/) | Mint a range of NFTs, approve a transfer, query royalties and burn a token. |
| [Verification failures](verification-failures/) | Compare six intentionally rejected contracts with the same builds using `--unverified`. |

## Requirements

| Task | What to prepare |
| --- | --- |
| Build and verify | Install Make. [Install the plugin or compiler](../README.md#quick-start) or [build locally](../README.md#build-locally). |
| Inspect a module | Install the [Stellar CLI](https://developers.stellar.org/docs/tools/cli/install-cli) and check `stellar contract info interface --help`. |
| Deploy, invoke or check Testnet | Use Bash and a Stellar CLI that supports protocol 30. Check `stellar --version`. These examples were exercised with 30.1.0. |

The [verified counter](verified-counter/) uses `conditions` and `apply`.
Use `rattle-soroban --version` to check that you have version 0.2.0 or later.

The Makefiles use `rattle-soroban` on `PATH` when available and otherwise run
Cargo. The packaged compiler includes an optimizer for local builds.
Testnet commands use the separate Stellar CLI.

To check an example without replacing the Wasm, use the
[Stellar CLI plugin](../plugin/) from the repository root.

```sh
stellar rattle verify examples/vault/vault.rt
```

The [comparison suite](../compiler/tests/parity/) runs all eight working
modules against their Rust SDK counterparts in local hosts.

## Build locally

From the repository root, choose a directory and stay there for the remaining commands.

```sh
cd examples/vault
make build
```

Look for `All functions verified.` The vault build writes `out/vault.wasm` and saves its proof inputs under `out/proof/`. No Stellar identity or network connection is needed after compiler setup.

| Command | Result |
| --- | --- |
| `make build VERBOSE=1` | Show the Wasm hash and details of both proof checks. |
| `make inspect` | Read the public interface of the local Wasm. |
| `make build-unverified` | Compile without proofs into `out/unverified/`. |
| `make inspect-unverified` | Inspect that separate output. |

The [failure examples](verification-failures/) have their own local commands and no deployment target.

## Deploy to Testnet

Use dedicated Testnet identities. The [shared script](testnet.sh) creates missing identities through Stellar CLI and funds them with Friendbot. It reuses existing aliases without requesting more funds. Keep secrets in the CLI key store.

| Example | CLI identities |
| --- | --- |
| Hello World | `rattle-hello` |
| Verified counter | `rattle-counter` |
| Membership and invoices | `rattle-beta-admin` and `rattle-beta-alice` |
| Vault | `rattle-beta-alice` and `rattle-beta-bob` |
| RWA and collectible | All four roles, including `rattle-beta-manager` |
| Optional RWA recovery | The four roles above and `rattle-beta-replacement` |

```sh
make deploy
make verify-deployed
```

`make deploy` runs a verified build, deploys a fresh instance with optimization disabled in the CLI and saves its ID in `out/contract-id.txt`. It prints a Stellar Expert link. Run it again only for a new instance. The RWA example also deploys a policy contract.

`make verify-deployed` fetches each live module, compares it byte for byte with the local build and replays the Wasm checks against the saved specification. Run `make build` to repeat the Rattle proof too. This checks the code installed at the ID. It says nothing about its current balances or configuration.

After a source or compiler change, the same public interface and
[storage layout](../compiler/soroban.md#storage-keys) can produce different
Wasm. Use a build that matches the deployment when checking an older ID.

Use the commands in the example's guide to interact with that instance. Reads use simulation, except for `make hello`, which submits a transaction so you can see the invocation on Testnet. Commands that change state submit transactions. All scripts select Testnet explicitly. Amounts for the built-in asset are in stroops, where `10000000` represents one Testnet XLM.

### After a Testnet reset

Fund each existing alias you plan to reuse and redeploy. For the vault, run the following in `examples/vault/`.

```sh
stellar keys fund rattle-beta-alice --network testnet
stellar keys fund rattle-beta-bob --network testnet
make deploy
```
