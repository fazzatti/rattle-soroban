# Examples

Start with a local proof. The shipping demo runs a full client sequence locally. The examples with Testnet scripts also support deployment.

Most examples define a contract struct, use `#[contractimpl]` for their
methods and take `Env` where they need a host service. The
[language guide](../compiler/soroban.md#read-a-contract) walks through the
syntax and shows how Rattle rules fit into a method.

To keep an existing storage format while enforcing a new business rule,
try [stock room quantities](quantity/). Build the same file with Rattle
and the pinned Rust SDK, then check accepted, missing and malformed values
and rollback after a failed read. This example has no Makefile or proof
step. From the repository root, run the [host comparison](quantity/#run-locally)
with `RUSTUP_TOOLCHAIN=1.96.0 RATTLE_STORAGE_ORDER=1 make test-host`.

The same command runs [ticket lookup](roster/). Search a sorted guest list,
read the first and last positions of a duplicate, and compute the SDK
fingerprint of the complete list. The example uses a private lookup key
with a public vector of ordinary ticket numbers.

For an existing SDK contract, compare [a stored Void and a missing entry](../compiler/tests/parity/presence/contract.rt),
[authorization through client fields](../compiler/tests/parity/clients/contract.rt)
and [exact interface bytes](../compiler/tests/parity/schemas/contract.rt).
The [paired host suite](../compiler/tests/parity/) exercises each example
with the Rust SDK, the annotated source and a mechanical migration.

For smaller paired examples, [route a ticket](../compiler/tests/parity/handoff/lib.rs),
[rank three bids](../compiler/tests/parity/priority/lib.rs), [charge two fees with a callback](../compiler/tests/parity/transforms/lib.rs)
or [convert a UTF-8 label](../compiler/tests/parity/editions/lib.rs).
Each directory contains the Rust guest and its annotated Rattle source.
Run the [comparison suite](../compiler/tests/parity/#run-the-suite) to
check the expected results on the Soroban host.

| Example | What you can try |
| --- | --- |
| [Hello World](hello-world/) | Prove the exact string a function returns. |
| [Verified counter](verified-counter/) | [Share two rules between getters](verified-counter/README.md#reuse-conditions), then compare public and owner-only writes and check the event. |
| [Workshop](workshop/) | Share voting rules, verify a booking total and name replies from attendance lists. Compare a refactor and replay an incorrect update locally. |
| [Timed pickup](pickup/) | Hold a token payment, claim before its deadline or refund the sender from the cutoff onward. Exercise both paths locally. |
| [Workshop credits](credits/) | Use the standard token client to transfer, approve, spend and burn a fixed local supply. |
| [Verified SEP-41 token](sep41/) | Compare a fixed-issuance token with OpenZeppelin Rust, inspect automatic build metadata and public docs, and replay matched Testnet receipts. |
| [Shipping estimates](shipping/) | Price a batch, save a capped quote, then check that rejection preserves the previous value. Runs locally from this checkout. |
| [Five laps](pace/) | Use a Rust workspace and feature flags to switch median algorithms. Compare both with their migrated versions and a verified personal best with authorization and an event. |
| [Membership](membership/) | Grant access until a ledger deadline and revoke it early. |
| [Invoices](invoice/) | Pay a merchant once in Testnet XLM or cancel an open invoice. |
| [Real-world asset (RWA)](rwa/) | Issue participation units, enforce eligibility in a second contract and freeze transfers. |
| [Vault](vault/) | Exchange Testnet XLM or [participation units](vault/#use-participation-units-as-the-asset) for shares, delegate transfers and redeem shares. |
| [Collectible](collectible/) | Mint a range of NFTs, approve a transfer, query royalties and burn a token. |
| [Verification failures](verification-failures/) | Compare six intentionally rejected contracts with the same builds using `--unverified`. |

For local data structures, [rotate a queue](../compiler/tests/parity/ring/lib.rs),
[edit a UTF-8 heading](../compiler/tests/parity/drafts/lib.rs) or [keep a
balance and an activation flag in typed slots](../compiler/tests/parity/slots/lib.rs).
These calls return their results directly without storing them.

For smaller porting examples, compare the [Rust adjustment parser](../compiler/tests/parity/parsing/lib.rs)
to its [annotated counterpart](../compiler/tests/parity/parsing/contract.rt).
The field `-12` becomes a signed adjustment. A zero instead returns error
code `5`. [Ticket redemption](../compiler/tests/parity/tickets/lib.rs)
demonstrates private variants and [settlement by account](../compiler/tests/parity/indexing/lib.rs)
combines repeated keys in sorted order. These routines use temporary
values. None writes to the ledger.

## Verification tour

Start with [a change review](proof-review/) and run the two commands
that reproduce a failing case. Then follow one of these paths.

| Question | Where to look |
| --- | --- |
| Can a delegate skip an allowance debit on a self-transfer? | [Fixed-issuance token](sep41/#review-the-proof) |
| Whose balance was used for the price and which way did it round? | [Vault](vault/#what-verification-covers) |
| Does an identity expire at the last ledger or the last second? | [Regulated units](rwa/#what-the-contracts-check) |
| Can a transfer leave a live approval or a stale index? | [Collectible](collectible/#verify-ownership-and-enumeration) |
| Does a refused redemption cost the holder any shares? | [Linked vault, asset and policy](../compiler/verification.md#link-the-regulated-vault) |

See the [language and evidence guide](../compiler/verification.md) for
the distinction between a contract proof and a host comparison.
Run [`make verify-examples`](../compiler/tests/#soroban-verification) from
the repository root to verify both code generation modes and replay
the five modules and the linked scenario locally.

## Requirements

| Task | What to prepare |
| --- | --- |
| Build and verify | Install Make. [Install the plugin or compiler](../README.md#quick-start) or [build locally](../README.md#build-locally). |
| Run the five-lap SDK comparison | Follow the [local workspace setup](pace/#run-the-local-demo) for Rust 1.96.0, the Wasm target and Stellar CLI. |
| Inspect a module | Install the [Stellar CLI](https://developers.stellar.org/docs/tools/cli/install-cli) and check `stellar contract info interface --help`. |
| Deploy, invoke or check Testnet | Use Bash and a Stellar CLI that supports protocol 30. Check `stellar --version`. These examples were exercised with 30.1.0. |

The [verified counter](verified-counter/) uses `conditions` and `apply`.
Use `rattle-soroban --version` to check that you have version 0.2.0 or later.

The Testnet Makefiles use `rattle-soroban` on `PATH` when available and otherwise run
Cargo. Credits, pace, pickup and shipping use Cargo to run the compiler from this checkout. The packaged compiler includes an optimizer for local builds.
Testnet commands use the separate Stellar CLI.

To check an example without replacing the Wasm, use the
[Stellar CLI plugin](../plugin/) from the repository root.

```sh
stellar rattle verify examples/vault/vault.rt
```

## Compare a contract with Rust

The [example list](../compiler/tests/host/public.tsv) pairs eleven Rattle
modules with [Rust SDK guests](../compiler/tests/host/guest/). The ten apps
include two contracts for the regulated asset, the token and its policy.
Pick a name from the left column, open its Rust `src/lib.rs` and compare
it with the file on the right.

For instance, [the invoice test](../compiler/tests/parity/tests/apps/assets.rs)
pays an invoice and tries to pay it again. Check the payer's balance after
both calls. [The membership test](../compiler/tests/parity/tests/apps/mod.rs)
moves the ledger to the expiry boundary and exercises revocation.
Follow the [comparison setup](../compiler/tests/parity/#run-the-suite) and
run `make test-parity` from the repository root to check these scenarios
against both builds. Use `make test-sdk` for the separate five-lap example.

### Extend a lease without changing code lifetime

Open [the Rattle lease](../compiler/tests/parity/leases/contract.rt) beside
[the Rust contract](../compiler/tests/parity/leases/lib.rs). A contract
has separate instance and code entries. The [paired tests](../compiler/tests/parity/tests/leases.rs)
start each case with fresh entries.

| Call | Remaining lifetime in this fixture |
| --- | --- |
| `both` | Both entries reach 30,000 ledgers. |
| `instance` | The instance reaches 31,000. Code keeps its initial lifetime. |
| `code` | Code reaches 32,000. The instance keeps its initial lifetime. |
| `limit_instance` | Only the instance gains 24,000 ledgers. |
| `limit_code` | Only code gains 26,000 ledgers. |

A missing contract rejects the extension. Repeated `limit` calls stop at
60,000 ledgers, and a subsequent `both` call cannot shorten either lifetime.

For a related storage example, run `make test-stellar` at the repository
root. The [ledger simulation](../compiler/tests/parity/tests/stellar/ttl.rs)
checks the last live ledger and the next one before reading the data.
After 5,000 ledgers, extending a persistent key uses a read-only footprint.
After 5,001, the simulation restores it with a writable entry. The temporary
key can be extended at 7,000 and is missing at 7,001, with no restoration.
Those numbers come from the example's controlled ledger settings.

## Build locally

From the repository root, choose a verified contract directory with a Makefile
and stay there for the remaining commands.

```sh
cd examples/vault
make build
```

Look for `All functions verified.` The vault build writes `out/vault.wasm` and saves its proof inputs under `out/proof/`. No Stellar identity or network connection is needed after compiler setup.
When you repeat a verified example build, the [build helper](build.sh)
uses fresh output paths. On success, it keeps the earlier module and
proof together under `out/<name>-build.*` and prints the directory.
Review bundles can contain source and concrete inputs. Keep them private.

| Command | Result |
| --- | --- |
| `make build VERBOSE=1` | Show the Wasm hash and details of both proof checks. |
| `make inspect` | Read the public interface of the local Wasm. |
| `make build-unverified` | Compile without proofs into `out/unverified/`. |
| `make inspect-unverified` | Inspect that separate output. |

The [credits](credits/), [shipping](shipping/) and [failure examples](verification-failures/) have their own local commands and no deployment target.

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
