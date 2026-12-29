# Real-world asset

[`rwa.rt`](rwa.rt) issues fictional participation units (TPU). A second contract, [`policy.rt`](policy.rt), decides who can hold them and applies limits to issuance and transfers. The token implements all 47 public methods of the [OpenZeppelin RWA example](https://github.com/OpenZeppelin/stellar-contracts/tree/2aedba571991ca2f13056146ef51ab73bb46f58d/examples/rwa/token).

This is a Testnet exercise. The eligibility flag is a demonstration of an issuer decision. It provides no identity checks, legal rights or compliance certification. Never put personal documents on the ledger.

### Who can do what?

| Role | Permissions in this example |
| --- | --- |
| Token administrator | Assign roles, pause or unpause, transfer or renounce administration. The stored administrator signs a pause even when the caller argument names someone else. |
| Manager | Issue, burn, freeze, recover and force transfers. Change the identity verifier or compliance module, including after issuance. |
| Policy administrator | Bind the token once, set eligible countries and approve or cancel a replacement. |
| Policy issuer | Enroll and revoke holders. The script assigns this job to the token manager. |
| Holder | Transfer eligible units and set an allowance. A spender can use that allowance up to and including its last ledger. |

The script uses separate administrator and manager identities. A fresh token
has no on-chain ID or version. The getters report `OnchainIdNotSet` (308)
and `VersionNotSet` (309) on fresh instances. Earlier deployments
with `IssuerID` keep their issuer and version. Check the
[upgrade tests](../../compiler/tests/host/tests/upgrades/).

Balance and freeze queries renew records for 518,400 ledgers when
501,120 or fewer remain. Role queries renew membership and role
administrator records for 1,555,200 ledgers at a threshold of 1,537,920.
The [lifetime rules](../../compiler/soroban.md#specifications) restrict
these queries to the requested key and specified renewal parameters.

New administration offers keep the `Candidate` and `Deadline` instance
keys and add a temporary `Offer` marker. An expired offer returns
`TransferExpired` (2203) until the marker is evicted. Afterwards there
is no pending transfer (2200). A pending offer from the previous layout
can still be claimed through its deadline. Regenerate event decoders
when upgrading. The public topics and payloads now match the reference.

## Build both contracts

Follow the [requirements](../README.md#requirements) and run from the repository root.

```sh
cd examples/rwa
make build
```

Expect two passing reports. The token uses `out/rwa.wasm` and `out/proof/`. The policy uses `out/policy.wasm` and `out/proof-policy/`. Run `make inspect` to see the token interface.

## Issue and transfer units on Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first. The [script](testnet.sh) deploys the policy, gives its address to the token as both verifier and compliance module, then binds the policy to the new token. The two IDs are saved in `out/policy-id.txt` and `out/contract-id.txt`. If only the final binding failed, `make bind` retries that step. Binding succeeds once.

```sh
make deploy
make verify-deployed
make enroll
make enroll ACCOUNT=rattle-beta-bob
make check
make mint
make batch_mint
make transfer
make balance
make balance ACCOUNT=rattle-beta-bob
make total_supply
```

`make enroll` grants eligibility for seven days in country code `1`. Alice is the default account. The manager issues 10 TPU to Alice, then one TPU each to Alice and Bob. Alice transfers one to Bob. On a fresh instance the final balances are `100000000` and `20000000`. The supply is `120000000`. One TPU has seven decimal places.

## Exercise the controls

Run these after issuance. Each pair can be tried independently.

| Action | Commands | What to observe |
| --- | --- | --- |
| Block Alice's transfers | `make freeze`, then `make transfer` | The token rejects the transfer with `AddressFrozen` (302). Run `make unfreeze` to restore access. |
| Lock part of a holding | `make lock AMOUNT=50000000`, then `make unlock AMOUNT=50000000` | The locked portion cannot be spent. |
| Pause the token | `make pause`, then `make paused` | The response is `true`. Use `make unpause` to resume. |
| Authorize Bob | `make approve AMOUNT=20000000`, then `make transfer_from` | `make allowance` returns `10000000` after one delegated transfer. |
| Move units as manager | `make forced_transfer` | One TPU moves from Bob to Alice. The manager can release the necessary part of a lock, even during a pause. |
| Reduce supply | `make burn AMOUNT=5000000` | Supply falls by half a unit. |
| Revoke eligibility | `make revoke`, then `make check` | The response is `false`. Re-enroll Alice before another transfer. |

## Recover a frozen holding

Start with a positive balance for Bob. This example uses a separate Testnet identity for the replacement. The first command creates and funds `rattle-beta-replacement` if it is missing.

```sh
make enroll ACCOUNT=rattle-beta-replacement
make freeze ACCOUNT=rattle-beta-bob
make approve_recovery ACCOUNT=rattle-beta-bob
make recovery_target ACCOUNT=rattle-beta-bob
make recover_balance ACCOUNT=rattle-beta-bob
make balance ACCOUNT=rattle-beta-replacement
make recovery_target ACCOUNT=rattle-beta-bob
make unfreeze ACCOUNT=rattle-beta-replacement
```

The policy administrator approves one replacement for one hour. To withdraw the approval before use, run `make cancel_recovery ACCOUNT=rattle-beta-bob`. The manager can execute the recovery only while the approval and eligibility are valid. The target can already hold units, provided the combined balance fits the policy limit. Use `REPLACEMENT=<alias>` on both approval and execution if you enrolled a different address.

With a positive balance, the policy consumes the approval. The target query
then returns no address. Partial locks and daily spending move with the
balance. Bob's freeze also applies to the new address, which the last
command unfreezes. The old account stays frozen until a manager clears it.
An empty source returns `false` and can still copy an existing freeze.
Older contracts' permanent retirement records remain in force.

## What the contracts check

Try these local checks from this directory. They use the 0.4.0 compiler.

```sh
rattle-soroban verify policy.rt --function verify_identity --expand --explain
rattle-soroban verify rwa.rt --function batch_transfer --explain
rattle-soroban verify-linked ../regulated-vault.toml
```

A grant lasts through its final ledger. A holder's eligibility instead ends
at the specified Unix second. The [policy](policy.rt) requires witnesses
before, at and after expiration and across a UTC day boundary. The
[asset](rwa.rt) proves supply conservation, matching allowance and expiry
entries and bounds on locked funds at successful method boundaries.
See [the batch proof](../../compiler/verification.md#regulated-assets-and-batches)
and [the linked settlement](../../compiler/verification.md#link-the-regulated-vault).

Try `rattle-soroban verify rwa.rt --function transfer --expand --explain`.
`muxed_zero` distinguishes a present ID of zero from no ID. `pause_first`
asks for the pause error even when the sender is frozen. `beyond_free`
uses a balance of 12 and a lock of 9. A normal transfer of 4 fails.
Compare `release_two` in `forced_transfer`, where an authorized transfer
of 5 can release 2 locked units. In `recover_balance`, `response(recovery)`
names the requested identity lookup. Its value remains conditional on the
external contract.

For a standard transfer the sender signs. The token checks both identities,
rejects muxed destinations, updates the two balances and calls the policy
with their previous values. A self-transfer keeps the balance unchanged.
The [client rules](../../compiler/soroban.md#contract-clients) check the
identity and policy calls, including their targets and arguments. The
[policy contract](policy.rt) has its own rules.

The policy accepts calls from the bound token and limits supply to
100,000 TPU, holdings to 1,000 TPU per address and outgoing transfers to
500 TPU per address per UTC day.

Batches run in input order and may revisit a holder. Matching empty
vectors are valid. The [per-item rules](../../compiler/soroban.md#verifying-a-vector-loop)
apply to the state left by the previous item. A failure on the last
item rolls back the entire transaction. The Soroban resource budget
limits how large a batch can run.

The [direct comparison](../../compiler/tests/README.md#contracts-implemented-in-rattle)
executes this implementation and the original OpenZeppelin Wasm separately.
The [Rust and Rattle tests](../../compiler/tests/parity/tests/apps/rwa.rs)
also compare exact storage, authorization and resource use for both
implementations of the token and its policy.
