# Soroban contracts in Rattle

## Requirements

Install the [compiler](../README.md#quick-start). Each directory contains the
Rattle source and a guide. Local checks require no signing key. To follow a
method from its rules to the resulting Wasm, start with the counter.

```sh
cd verified-counter
work=$(mktemp -d)
rattle-soroban verify counter.rt --function increment
rattle-soroban build counter.rt --smt-dir "$work/proof" -o "$work/counter.wasm"
rattle-soroban verify "$work/proof/spec.json" "$work/counter.wasm"
```

The first command that invokes Rattle checks a single function. The build checks
the whole contract. The last command checks the saved module against its
specification. See the [verification guide](../compiler/verification.md) for
the scope of each check.

## Choose an example

| Example | What to look for |
| --- | --- |
| [Hello world](hello-world/) | A constant return value and an empty read set |
| [Verified counter](verified-counter/) | Two stored values and a shared rule for their getters |
| [Membership](membership/) | An exclusive ledger deadline and administrator authorization |
| [Invoice](invoice/) | Preventing a second payment and handling a failed token call |
| [Pickup](pickup/) | A deadline that separates claim and refund |
| [Shipping](shipping/) | A bounded loop, rounding and an optional spending cap |
| [Pace](pace/) | A median, a persistent record and an event |
| [Quantity](quantity/) | Validating a private type while keeping its existing ledger encoding |
| [Roster](roster/) | Sorted ticket lookups and a digest of the list |
| [Credits](credits/) | A fixed supply and delegated spending |
| [SEP-41](sep41/) | An interface profile, allowances and a token invariant |
| [Collectible](collectible/) | Ownership, enumeration and royalties |
| [Real-world asset](rwa/) | A token and an external eligibility policy |
| [Vault](vault/) | Share accounting, rounding and a linked asset |
| [Workshop](workshop/) | Reusable rules, invariants and external call results |
| [Proof review](proof-review/) | Checking a refactor and replaying a failing case |
| [Verification failures](verification-failures/) | Six deliberate violations and their diagnostics |

For a check across three contracts, run this from the repository root.

```sh
rattle-soroban verify-linked regulated-vault.toml
```

The [manifest](../regulated-vault.toml) names the vault, token and policy.
The [linked verification guide](../compiler/verification.md#link-the-regulated-vault)
explains the assumptions each step makes.

## Deploy to Testnet

The guides that include `deploy.sh` use the Stellar CLI. Choose an existing
funded Testnet identity and replace `alice` with its local alias. The RWA
example needs a second alias for the issuer. Keep private keys outside this
directory. These scripts build verified Wasm in a temporary directory, submit
a fresh deployment and print the contract ID on standard output. They send
the build directory and any additional IDs to standard error.

```sh
cd hello-world
id=$(bash deploy.sh alice)
stellar contract invoke --network testnet --source alice --id "$id" --send=no -- hello
```

A call with `--send=no` only simulates the invocation. The deployment itself
and calls with `--send=yes` submit transactions. Use Testnet funds only.
