# Expiring membership

[`membership.rt`](membership.rt) stores an exclusive ledger deadline for each member. Only the administrator can grant or revoke access. `active` is a read-only method.

The administrator lives under the instance symbol `Admin`. Each expiry
uses the persistent key `DataKey::Expires(member)`. The
[language guide](../../compiler/soroban.md#read-a-contract) explains why
a missing entry and a past deadline both return `false`.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build membership.rt --smt-dir "$work/membership" -o "$work/membership.wasm"
rattle-soroban verify "$work/membership/spec.json" "$work/membership.wasm"
```

## Deploy to Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first.

```sh
id=$(bash deploy.sh alice)
member=$(stellar keys public-key alice)
stellar contract invoke --network testnet --source alice --id "$id" --send=no -- active --member "$member"
```

The deployment sets `alice` as administrator. A new member has no entry,
so `active` returns `false`. The administrator can call `grant` with the
member address and a future ledger number as `until`. At that ledger the
membership has expired. Calling `revoke` removes the entry earlier.
