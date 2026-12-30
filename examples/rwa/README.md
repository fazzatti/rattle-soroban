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
when upgrading. The public topics and payloads follow the OpenZeppelin interface.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build policy.rt --smt-dir "$work/policy" -o "$work/policy.wasm"
rattle-soroban verify "$work/policy/spec.json" "$work/policy.wasm"
rattle-soroban build rwa.rt --smt-dir "$work/rwa" -o "$work/rwa.wasm"
rattle-soroban verify "$work/rwa/spec.json" "$work/rwa.wasm"
```

## Deploy to Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first.
Use different local identities for the administrator and issuer.

```sh
id=$(bash deploy.sh alice issuer)
```

The script deploys the policy first, installs its address as both the
compliance and identity module, then calls `bind_token`. The issuer
manages eligibility and issues units. The policy administrator can
approve a replacement for a frozen holding. A batch that fails on any
item must leave the original balances in place.

## What the contracts check

Try these local checks from this directory. They use the 0.4.0 compiler.

```sh
rattle-soroban verify policy.rt --function verify_identity --expand --explain
rattle-soroban verify rwa.rt --function batch_transfer --explain
rattle-soroban verify-linked ../../regulated-vault.toml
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

The [host tests](../../compiler/tests/host/tests/rwa/) exercise these
contracts together.
