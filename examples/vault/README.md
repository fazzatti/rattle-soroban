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

## Build locally

Check the [requirements](../README.md#requirements) and run these commands from the repository root.

```sh
cd examples/vault
make build
make inspect
```

The verified contract is `out/vault.wasm`. `make inspect` uses Stellar CLI and lists the constructor and 25 callable methods.

## Deposit and redeem on Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet). The [script](testnet.sh) resolves the native Stellar Asset Contract on Testnet, then deploys the vault with Alice as the transaction source. All amounts are integers. The default share scale is seven decimal places.

```sh
make deploy
make verify-deployed
make query_asset
make preview_deposit AMOUNT=50000000
make deposit AMOUNT=50000000
make balance
make total_assets
```

For a fresh vault with the default scale, all four amounts are `50000000`. Alice exchanged five Testnet XLM for five shares.

```sh
make mint
make transfer
make approve AMOUNT=20000000
make transfer_from
make allowance
make withdraw
make redeem
make balance
make balance ACCOUNT=rattle-beta-bob
make total_assets
make total_supply
```

Alice mints one more share, sends one to Bob and authorizes Bob to move two. Bob uses one share of that allowance. Alice withdraws one XLM and redeems one share. With no other deposits or donations, Alice and Bob have `20000000` shares in base units each. The vault holds `40000000` stroops and has `40000000` base units of shares outstanding.

## Preview an operation

Run a preview with the same `AMOUNT` you plan to submit. A preview simulates current state. Another transaction can change the result before submission.

| Operation | Amount supplied | Preview | Result and rounding |
| --- | --- | --- | --- |
| `make deposit` | Assets in | `make preview_deposit` | Shares issued, down |
| `make mint` | Shares wanted | `make preview_mint` | Assets required, up |
| `make withdraw` | Assets wanted | `make preview_withdraw` | Shares required, up |
| `make redeem` | Shares in | `make preview_redeem` | Assets returned, down |

The formulas use `I256` intermediates, one virtual asset unit and `10^offset` virtual share units. `make deploy OFFSET=2` starts a new instance with 100 virtual share units and nine share decimals. Allowed offsets run from 0 through 10.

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

The [host tests](../../compiler/tests/host/tests/vault/) execute the Wasm against a Stellar Asset Contract. The [OpenZeppelin tests](../../compiler/tests/README.md#openzeppelin-contracts) also compare rounding after a donation and a deposit and withdrawal cycle.

### Check the quote and the settlement

Run from this directory with the 0.4.0 compiler on `PATH`.

```sh
rattle-soroban verify vault.rt --function preview_deposit --expand --explain
rattle-soroban verify vault.rt --function redeem --explain
rattle-soroban verify-linked ../regulated-vault.toml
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

## Use participation units as the asset

You can also connect two Rattle contracts. First complete the [RWA issuance walkthrough](../rwa/README.md#issue-and-transfer-units-on-testnet). Leave Alice enrolled with two or more unlocked TPU and the token unpaused. Start in `examples/vault/`.

```sh
make deploy ASSET=rwa
make verify-deployed ASSET=rwa
make query_asset ASSET=rwa
```

This instance uses the RWA from `../rwa/out/contract-id.txt`. Its own ID is stored separately in `out/rwa-vault-id.txt`. The default commands still target the XLM vault.

The RWA policy checks both parties. Before enrollment a deposit fails at the vault's identity check and issues no shares. To exercise a successful round trip, enroll the vault as a holder, deposit two units and redeem them.

```sh
pool=$(cat out/rwa-vault-id.txt)
make -C ../rwa enroll ACCOUNT="$pool"
make -C ../rwa check ACCOUNT="$pool"
make deposit ASSET=rwa AMOUNT=20000000
make total_assets ASSET=rwa
make -C ../rwa balance ACCOUNT="$pool"
make redeem ASSET=rwa AMOUNT=20000000
make total_supply ASSET=rwa
```

The two balance queries should both return `20000000`. After redemption the supply returns to zero. A share transfer by itself does not run the underlying RWA policy. A recipient must still be eligible to receive units at redemption.

The [paired local test](../../compiler/tests/parity/tests/apps/vault/rwa.rs)
runs the vault, token and policy together in separate Rust SDK and Rattle
hosts. After Alice deposits two TPU, she transfers her shares to Bob.
Bob can hold the shares before enrollment. Redeeming them fails with
policy error `3` without a grant and error `4` with a grant for a country
the policy excludes. Each rejection preserves the ledger and publishes
no events. After enrollment in country `1`, the same redemption pays
Bob two TPU and brings the share supply back to zero. Run `make test-parity`
at the repository root to compare the authorization trees, events and balances.
