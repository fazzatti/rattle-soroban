# Expiring membership

[`membership.rt`](membership.rt) stores an exclusive ledger deadline for each member. Only the administrator can grant or revoke access. `active` is a read-only method.

The administrator lives under the instance symbol `Admin`. Each expiry
uses the persistent key `DataKey::Expires(member)`. The
[language guide](../../compiler/soroban.md#read-a-contract) explains why
a missing entry and a past deadline both return `false`.

## Build locally

Check the [requirements](../README.md#requirements) and start at the repository root.

```sh
cd examples/membership
make build
```

Expect `out/membership.wasm` and the proofs for the constructor, `grant`, `active` and `revoke`.

## Try it on Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first.

```sh
make deploy
make verify-deployed
make active
make grant
make active
make revoke
make active
```

On a fresh instance, the three reads return `false`, `true` and `false`. The [script](testnet.sh) grants Alice access until 17,280 ledgers after the ledger observed during setup of the call. The contract checks `ledger::sequence() < Expires[member]`, so access ends at the deadline itself. Revocation removes the entry immediately.

The deadline is application state. A storage entry's time to live is a separate Soroban mechanism.
