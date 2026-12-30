# A verified SEP-41 token

[The Rattle contract](token.rt) implements the ten methods of the
[Soroban token interface](https://docs.rs/soroban-sdk/30.1.0/soroban_sdk/token/trait.TokenInterface.html).
It uses the storage and event conventions of
[OpenZeppelin Base](https://github.com/OpenZeppelin/stellar-contracts/tree/bb10b0a51dd331e6cacb6adf7bf87b706e413a12/packages/tokens/src/fungible).
The approval rules show how to share a specification across methods.

The constructor gives one owner 1,000,000,000,000 base units, or 100,000
TST41 with seven decimals. The supply can decrease by burning. There is no
subsequent mint, admin, upgrade method or public supply extension.

The contract follows the OpenZeppelin event encodings permitted by
[SEP-41](https://github.com/stellar/stellar-protocol/blob/master/ecosystem/sep-0041.md#events).
Plain transfers emit a single amount. Muxed transfers emit a map with
`amount` and `to_muxed_id`. Approvals, burns and the initial mint also
use maps. An indexer that only accepts an approval vector or a bare burn
amount as illustrated in the SDK trait docs will need to handle maps too.

## Documentation, metadata and proofs

The token publishes SDK-style documentation on its functions and
a description through `contractmeta!`. A direct build adds `rattlever`
and `sdkcompat`. See the [language guide](../../compiler/soroban.md).

In `token.rt`, the extra Rattle clauses state what each method reads,
what may change, which authorizations it requests, when it rejects a
call, and the resulting values and events. For example, a transfer between
different accounts conserves their combined balance. A self-transfer must
restore the original balance. A positive delegated spend reduces a live
allowance by exactly the amount spent and preserves the expiration ledger.

The proofs cover the declared model and its assumptions, including
well-formed storage, a nonnegative stored allowance where required and
available metadata for successful reads. Verifying a Wasm binds it to the
checked source. The proof does not certify the whole compiler, host or
network.

## Review the proof

Run from this directory with the [0.4.0 compiler](../../README.md#build-locally).

```sh
proof=$(mktemp -d)
rattle-soroban verify token.rt --function transfer_from --expand --explain
rattle-soroban build token.rt --profile sep41@0.5.2 --smt-dir "$proof/base" -o "$proof/token.wasm"
rattle-soroban verify token.rt --profile sep41@0.5.2 --compare "$proof/base/receipt.json"
```

Find `self_transfer` in [token.rt](token.rt). The owner starts with 12 and
the delegate with a grant of 7 through ledger 80. Spending 3 at ledger 80
leaves the balance at 12 and the grant at 4. `cover` requires this case to
exist. `fungible::move_exact` and `grant::spend` establish the result for
all admitted inputs. Both delegated functions reuse `spend_grant`. The
`transfer_outcomes` group ties the example to the first error at ledger
81. The record still has 4 units then, but its **spendable** amount
is zero. These examples describe separate cases in the model.

Check `approve` for replacement, revocation, invalid deadline and the first
error when more than one input is invalid. `balance` requires the renewal
on a present key. The module-level conservation law adds all live balances
and cumulative burns. The [profile](../../compiler/verification.md#the-token-profile)
adds an independent event and signature checklist. Rebuilding from source
checks the selected profile again.

The build writes a verified Wasm and its proof files under the temporary
directory. The final command should report that the previous guarantees
were retained. These commands run locally without submitting a transaction.

## Attribution

This example adapts OpenZeppelin's fungible token design and documentation.

```text
MIT License

Copyright (c) 2024 OpenZeppelin

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
