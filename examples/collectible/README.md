# Collectible

[`collectible.rt`](collectible.rt) combines an enumerable NFT collection, consecutive minting and royalties. Its interface includes the constructor and all methods in [OpenZeppelin's enumerable NFT example](https://github.com/OpenZeppelin/stellar-contracts/tree/2aedba571991ca2f13056146ef51ab73bb46f58d/examples/nft-enumerable).

`DataKey::Owner(token_id)` records one owner per token. The separate
`DataKey::Tokens((owner, index))` entries let callers enumerate that owner's
tokens. Moving a token between owners updates both indexes. A transfer to
the same owner clears that token's approval without reordering the collection.

## Compatibility

The shared methods use OpenZeppelin's event topics, named payload fields and
error numbers. For example, an unknown token returns `200`. An out-of-range
owner index returns `208` and a global index returns `209`. Refresh bindings
and event decoders when upgrading. Existing owner, approval and index keys
are unchanged. Batch minting and royalties are additional example methods.

Queries for owners, balances and token indexes refresh existing records
for 518,400 ledgers once 501,120 or fewer remain. The URI and approval
queries also refresh ownership. Their [lifetime permissions](../../compiler/soroban.md#specifications)
leave the stored values protected.

Use zero as the approval deadline to revoke a grant. The event identifies
the previous delegate. Repeating the revocation emits no second event.
The contract keeps the existing approval keys. A temporary marker keyed
by token ID follows the lifetime of each new grant. Revoking an expired
grant can still emit an event while the ledger retains it. Once the host
evicts the temporary entry, there is no revocation event.
A positive deadline must be between the current ledger and the host's last
permitted ledger, inclusive. The constructor accepts up to 200 bytes for
the URI prefix, 40 for the name and 10 for the symbol. With an empty prefix,
`token_uri` returns an empty string for any existing token.

## Build locally

Follow the [requirements](../README.md#requirements) and start at the repository root.

```sh
cd examples/collectible
make build
```

The compiler verifies the rules and saves `out/collectible.wasm`.

## Verify ownership and enumeration

From this directory, use the 0.4.0 compiler to compare a single method
with the complete [enumeration proof](../../compiler/verification.md#collectibles).

```sh
rattle-soroban verify collectible.rt --function transfer --expand --explain
rattle-soroban verify collectible.rt --explain
```

A transfer sets the destination owner and clears both approval entries.
`self_with_approval` requires an instance where the owner stays the same
and an approval actually exists at entry. `swap_tail` requires two owned
tokens and removal at index zero. `last_token` covers burning the final
global token. Compare `last_operator_ledger` with `operator_expired` to
see the inclusive deadline. The whole-contract check covers the constructor and all
writers. It relates every token to its owner's list and the global list
in both directions, including a swap with the last token after removal.
Find `mint_range` for successful ranges of one and eight, and the specified
errors at zero and nine. These cases document this contract's range policy.

## Mint and transfer on Testnet

Follow the [Testnet setup](../README.md#deploy-to-testnet). The [script](testnet.sh) uses the admin as issuer, Alice as the initial holder and Bob as the recipient. New IDs begin at zero.

```sh
make deploy
make verify-deployed
make mint_range
make mint_with_royalty
make approve ID=1
make transfer_from ID=1
make owner_of ID=1
make token_uri ID=3
make royalty_info ID=3
make burn ID=2
make total_supply
```

The first mint issues IDs 0 through 2 to Alice. The next issues ID 3 with a 5% royalty. Alice authorizes the manager to transfer ID 1 to Bob. Check that `make owner_of ID=1` matches `stellar keys public-key rattle-beta-bob`. ID 3 has the demonstration URI `https://example.org/nft/3`. The royalty query returns the manager and `500` for the default price of `10000`. It only calculates a quote. After Alice burns ID 2 the supply is `3`.

## Inspect enumeration

```sh
make get_token_id INDEX=2
make get_owner_token_id ACCOUNT=rattle-beta-bob INDEX=0
```

Burning a token fills its index with the last live ID. The first command returns `3` and the second returns `1`. Enumeration positions can change. IDs are never recycled.

The contract implements the enumerable NFT interface. Its extra `mint_range` method returns the **first** new ID, so the first batch returns `0`. OpenZeppelin's separate consecutive-mint example returns the last ID.

Use `make mint_range COUNT=8` to try the largest batch. `make mint_with_royalty BPS=250` sets a 2.5% royalty on the next token. See the [host tests](../../compiler/tests/host/tests/collectible/) for approval expiry, royalty overrides and index updates.
