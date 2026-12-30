# Tokenized vault

Deposit Stellar Testnet XLM and receive transferable shares. [`vault.rt`](vault.rt) implements the public interface of the [OpenZeppelin vault example](https://github.com/OpenZeppelin/stellar-contracts/tree/2aedba571991ca2f13056146ef51ab73bb46f58d/examples/fungible-vault). Nonzero conversions read the underlying balance. A zero amount converts to zero without this read. Direct transfers to the vault can change the share price.

Balances use `DataKey::Shares(owner)`. The allowance key
`DataKey::Allowance((owner, spender))` deliberately nests the address pair.
Flattening the pair would make existing approvals unreachable. See
[storage keys](../../compiler/soroban.md#storage-keys).

A `balance` query renews an existing share record for 518,400 ledgers
when its remaining lifetime reaches 501,120 or less. The
[`modifies` rule](../../compiler/soroban.md#specifications) permits this
refresh. It rejects any write to the balance, including the same amount.

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build vault.rt --smt-dir "$work/vault" -o "$work/vault.wasm"
rattle-soroban verify "$work/vault/spec.json" "$work/vault.wasm"
```

## Deploy to Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet) first.

```sh
id=$(bash deploy.sh alice)
stellar contract invoke --network testnet --source alice --id "$id" --send=no -- total_supply
```

The default underlying asset is Testnet XLM. To use another compatible
asset, pass its contract ID as the second argument to `bash deploy.sh alice`.
For the [participation token](../rwa/), enroll the vault and both parties
in the policy before attempting a deposit or redemption.

## Preview an operation

Run a preview with the same `AMOUNT` you plan to submit. A preview simulates current state. Another transaction can change the result before submission.

| Operation | Amount supplied | Preview | Result and rounding |
| --- | --- | --- | --- |
| `deposit` | Assets in | `preview_deposit` | Shares issued, down |
| `mint` | Shares wanted | `preview_mint` | Assets required, up |
| `withdraw` | Assets wanted | `preview_withdraw` | Shares required, up |
| `redeem` | Shares in | `preview_redeem` | Assets returned, down |

The formulas use `I256` intermediates, one virtual asset unit and `10^offset` virtual share units. An offset of two starts a new instance with 100 virtual share units and nine share decimals. Allowed offsets run from 0 through 10.

## Limits and edge cases

`max_mint` reserves space for virtual shares and limits the purchase to an
amount payable in `i128` assets. `max_deposit` is the last amount before the
rounded share count would exceed that limit. Both limits apply to every
receiver. The underlying token can still refuse a transfer.

For example, deposit 100 base units with offset zero and donate another 101
directly to the vault. The effective price becomes 202 assets for 101 shares.
Depositing one unit now fails with error `411`. Depositing two issues one share.
A zero deposit succeeds and emits the deposit event. A positive redemption
that rounds to zero fails. A balance too small to redeem has `max_redeem` zero.

This version follows OpenZeppelin’s errors and event payloads. In particular
`approve` publishes named fields. Regenerate bindings and update any consumers
of the previous event format. Existing share, allowance, expiry and virtual
share keys remain valid. A transfer to the sender preserves the balance.
`transfer_from` spends allowance even when the spender is the owner.

## What verification covers

The rules constrain authorization, storage keys, exact token calls, changes to shares and supply, and the emitted events. They assume a successful call to the underlying asset obeys the expected interface. A contract that lies about its balance or charges extra fees falls outside that assumption.

The [host tests](../../compiler/tests/host/tests/vault/) execute the Wasm against a Stellar Asset Contract.

### Check the quote and the settlement

Run from this directory with the 0.4.0 compiler on `PATH`.

```sh
rattle-soroban verify vault.rt --function preview_deposit --expand --explain
rattle-soroban verify vault.rt --function redeem --explain
rattle-soroban verify-linked ../../regulated-vault.toml
```

Look for `empty` and `donated` in `preview_deposit`. With zero supply
and one virtual share, depositing one asset produces one share in an empty
pool and zero after a one-unit donation. A limit and a price can come from
different balance calls. The [rounding laws](../../compiler/verification.md#state-the-rounding-direction)
bind each direction to its actual quote. The global share invariant and
paired grant entries have separate preservation obligations.

The last command checks the [pinned regulated asset scenario](../../compiler/verification.md#link-the-regulated-vault)
offline. Bob's redemption fails first because he lacks eligibility and
then because his country is disallowed. Both failures restore the shares.
After valid enrollment, the same request settles exactly once under the
listed assumptions. The command operates entirely on local inputs.
