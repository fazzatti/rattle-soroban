# A verified SEP-41 token and an OpenZeppelin reference

Both contracts implement the ten methods of the Soroban SDK 30.1.0
[`TokenInterface`](https://docs.rs/soroban-sdk/30.1.0/soroban_sdk/token/trait.TokenInterface.html).
The [Rust contract](rust/src/lib.rs) calls
[OpenZeppelin Base](https://github.com/OpenZeppelin/stellar-contracts/tree/bb10b0a51dd331e6cacb6adf7bf87b706e413a12/packages/tokens/src/fungible)
at the revision in [Cargo.toml](rust/Cargo.toml). The [Rattle contract](token.rt)
implements the same storage layouts, ledger lifetimes, authorization requests,
errors, events and public interface. See the [upstream license](OPENZEPPELIN-LICENSE).

The constructor gives one owner 1,000,000,000,000 base units, or 100,000
TST41 with seven decimals. The supply can decrease by burning. There is no
subsequent mint, admin, upgrade method or public supply extension. Use a new
instance for each run. These examples are experimental.

Both implementations follow the OpenZeppelin event encodings permitted by
[SEP-41](https://github.com/stellar/stellar-protocol/blob/master/ecosystem/sep-0041.md#events).
Plain transfers emit a single amount. Muxed transfers emit a map with
`amount` and `to_muxed_id`. Approvals, burns and the initial mint also
use maps. An indexer that only accepts an approval vector or a bare burn
amount as illustrated in the SDK trait docs will need to handle maps too.

## Documentation, metadata and proofs

Both sources use SDK-style `///` documentation on exported functions and
`contractmeta!(key = "description", val = "Fixed issuance for SEP-41 Testnet comparisons.")`.
Read documentation from `contractspecv0` and key/value labels from
`contractmetav0`. Direct protocol 30 builds automatically add `rattlever`
and `sdkcompat`. The latter is the targeted SDK version. Only the Rust
guest links the Rust SDK. See [the compiler guide](../../compiler/soroban.md)
and [journal](../../compiler/tests/parity/journal/contract.rt) for more custom keys.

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
network. The host checks below exercise the actual guests, including TTL
behavior, authorization failures, errors and rollback.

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
is zero. The [paired SDK host case](../../compiler/tests/host/tests/sep41.rs)
`delegated_boundary` starts from issuance, burns down to 12, approves 7
and performs this sequence in both guests. It also checks a zero transfer
and a replacement grant. The symbolic cases are separate witnesses.

Check `approve` for replacement, revocation, invalid deadline and the first
error when more than one input is invalid. `balance` requires the renewal
on a present key. The module-level conservation law adds all live balances
and cumulative burns. The [profile](../../compiler/verification.md#the-token-profile)
adds an independent event and signature checklist. Rebuilding from source
checks the selected profile again. The receipt is private review material.

## Build without submitting transactions

Run from the repository root. Follow the [compiler prerequisites](../../compiler/README.md),
install Rust 1.96.0 with `wasm32v1-none`, Stellar CLI 30.1.0, Z3 and Python
3.11 or newer. The Rust reference uses a 32 KiB stack for this workload.
Check stack needs independently for other applications.

For an automated check run `make test-sep41` from the repository root.
It compares each compiler setting against the same Rust build on the
local SDK host. It checks the Colibri client without signing or submitting
transactions. Use `make test-release` for the offline receipt and dashboard
tests. The following commands keep a copy of the memory build for inspection.

```sh
set -eu
example=examples/sep41
out="$(mktemp -d)"
make target/prover/ready
cargo build --locked --release --bin rattle-soroban
compiler="$PWD/target/release/rattle-soroban"
"$compiler" build "$example/token.rt" --optimize-for memory \
  --profile sep41@0.5.2 --smt-dir "$out/proof" -o "$out/rattle.wasm" --verbose
"$compiler" verify "$out/proof/spec.json" "$out/rattle.wasm"

export STELLAR_CLI="$(command -v stellar)"
RUSTUP_TOOLCHAIN=1.96.0 CARGO_BUILD_RUSTFLAGS="-C link-arg=-zstack-size=32768" \
  "$STELLAR_CLI" --no-cache contract build --locked --optimize=true \
  --manifest-path "$example/rust/Cargo.toml" --out-dir "$out/rust"

SEP41_ARTIFACTS="$out" CARGO_TARGET_DIR="$PWD/target/host" \
  cargo +1.96.0 test --locked --manifest-path compiler/tests/host/Cargo.toml \
  --test sep41 -- --ignored
cargo +1.96.0 test --locked --manifest-path "$example/testnet/Cargo.toml"
python3 -B -m unittest discover -s "$example" -p 'test_*.py'
```

Expect `All functions verified.` for the constructor and ten methods,
a Rust file at `$out/rust/sep41_oz.wasm`, and passing paired host,
workload and analysis tests. Preserve the direct Wasm unchanged after
verification. `proof/queries.json` identifies the exact spec, Wasm and
eleven violation queries. Each violation query must give `unsat` and
each witness must give `sat`. Check both with the actual saved inputs.

```sh
python3 -B compiler/tests/parity/resources/replay.py --bundle "$out/proof" "$out/rattle.wasm"
```

The memory setting defers the first 64 KiB on the four getters that
can work directly with host values. To prioritize CPU, use the default
or pass `--optimize-for cpu` in a separate output directory. Use the
corresponding proof manifest for each build. Neither setting changes
the contract source, caller arguments or stored values. The
[local Quickstart procedure](../../compiler/tests/parity/resources/rpc/colibri/README.md#measure-the-sep-41-workload)
includes boxed allowances, both transfer forms and missing, live and
expired grants. Only the ten standard rounds enter the comparison.

## Replay a completed capture offline

Use Python 3.11 or newer and the compiler checkout used to create the
capture. The artifact reader checks `rattlever` against the compiler
manifest and the declared SDK target against 30.1.0. Changing the
compiler version changes the Wasm hash and the proof binding.

Use a **copy** of a complete capture. No account, signing command, RPC,
or Testnet access is needed. Set `cap` to its directory. Set `STELLAR_CLI`
to the path to Stellar CLI 30.1.0 for local XDR decoding.

For a refreshed comparison with a `readback/` directory, run
`python3 -B examples/sep41/paired.py "$cap"`. It expects 224 applied
transactions. Four setup transactions and twenty independent allowance
checks remain separate from the 100 pairs of routine calls. It regenerates
`comparison.html`, `resource-fees.csv`, `measurements.csv` and
`storage-audit.json` from the receipts. The measurements table adds
CPU, memory and the other observed counters to the same fee rows.
The ledger audit compares access modes, typed keys, byte counts,
state transitions and lifetime changes. Each contract has its own ID
and code hash. Renewing to a common expiry from a later ledger can buy
fewer ledgers of storage.

The three buttons show how the same calls compare on resource fees
excluding rent, CPU instructions and metered memory. Select any button
for its method and transaction detail. The rounds menu applies to all
three at once. The first round includes initial writes. Rounds 2–10
reuse those entries. Each percentage compares the selected Rattle
total with the corresponding Rust total. A method that uses ten times
as many Rust instructions has ten times the influence on the CPU change.
Memory uses its own baseline and sums the metered bytes from each call.
For each metric the board identifies the largest Rust contributor and
shows its share of that total. Changing the rounds recalculates both.
A zero Rust total has no percentage change.

For an initial run with no separate readbacks, use the original replay.

```sh
example=examples/sep41
python3 -B "$example/receipts.py" "$cap"
python3 -B "$example/artifacts.py" "$cap"
python3 -B "$example/analysis.py" "$cap/rows.jsonl"
python3 -B "$example/dashboard.py" "$cap"
```

Expect four confirmed setup transactions and 200 applied calls.
`receipts.py` checks the signed Testnet payloads, hashes, inputs, results,
events, storage and TTL transitions, ledger snapshot and public Horizon
history. `artifacts.py` extracts the deployed code and matches the 17
spec entries including documentation. `$cap/spec.json` is the decoded
interface. Use the separate compiler output `$out/proof/spec.json` for
`"$compiler" verify "$out/proof/spec.json" "$cap/rattle.wasm"`.

Open `comparison.html` locally or read `setup.csv`, `rows.csv`,
`summary.csv`, `report.md`, `state.json` and `interface.md`.
CPU and memory come from applied Core diagnostics in `getTransaction`.
The metered bytes are per invocation. The raw evidence preserves applied
resource fees and storage rent in stroops. The dashboard and
`resource-fees.csv` subtract rent from the applied resource fee on
each transaction. They exclude inclusion charges, bids and simulated
estimates. The two uploads and constructors remain separate.

## A new public Testnet run

**The deployment commands and `--submit-testnet` below sign transactions,
spend Testnet fees and change ledger state.** Skip this section to analyze
an existing run. Never rerun a deployment to recover a lost response.
Reconcile its transaction hash and account history first.

The full setup audit assumes protocol 30, two new uploads, two fresh
instances and the initial 120,960-ledger persistent TTL. If either code
hash is already installed, reuse its original capture for this analysis.
A cached upload is a different experiment. Network resets and RPC
retention can make older evidence unavailable.

1. Use fresh Testnet-only CLI aliases `rattle-sep41-owner` and
   `rattle-sep41-spender` in the global Stellar config, both funded.
   Choose a third distinct account address as the recipient. Keep all
   key material out of the capture. Use the default Testnet network and
   the exact files from the build above.
2. For each Wasm, run the following once, starting with the Rust file
   and then setting `wasm="$out/rattle.wasm"`. Record both transaction
   hashes and the returned contract ID for each deployment. Retain the
   already optimized Rust Wasm and the exact verified direct Wasm.

```sh
wasm="$out/rust/sep41_oz.wasm"
owner="$("$STELLAR_CLI" --config-dir "$HOME/.config/stellar" keys address rattle-sep41-owner)"
"$STELLAR_CLI" --no-cache --config-dir "$HOME/.config/stellar" contract deploy \
  --wasm "$wasm" --inclusion-fee 10000 --source rattle-sep41-owner \
  --rpc-url https://soroban-testnet.stellar.org \
  --network-passphrase 'Test SDF Network ; September 2015' \
  --optimize=false -- --owner "$owner"
```

3. Create a fresh directory `cap` with `settings.json`. Replace each
   placeholder with the matching public value. Use numeric byte sizes
   and one absolute expiration ledger between 2,001 and 120,000 ledgers
   ahead of Testnet. Use the same expiration throughout the run.

```json
{
  "rust": "<Rust C address>", "rattle": "<Rattle C address>",
  "owner": "<owner G address>", "spender": "<spender G address>",
  "recipient": "<recipient G address>",
  "hashes": {"rust": "<hex SHA-256>", "rattle": "<hex SHA-256>"},
  "sizes": {"rust": 0, "rattle": 0},
  "expiry": 0
}
```

4. Assign the four transaction hashes to the shell variables below.
   `capture.py` performs read-only RPC and Horizon requests. The Rust
   [Colibri client](testnet/src/main.rs) prints the workload locally with
   `--plan`. Check the plan before using its separate submission mode.

```sh
python3 -B "$example/capture.py" "$cap" --setup \
  "$rust_upload" "$rust_deploy" "$rattle_upload" "$rattle_deploy"
client="$example/testnet/Cargo.toml"
cargo +1.96.0 run --locked --manifest-path "$client" -- "$cap" --plan > "$cap/plan.jsonl"
```

5. The next command submits up to **200** one-operation Testnet transactions.
   The client checks the network, deployed hashes, account aliases,
   simulated result and authorization. It records the planned transaction
   hash before broadcast. On interruption, use the same directory and
   settings. A claimed transaction can only be looked up. Investigate any
   unresolved hash before taking further action.

```sh
cargo +1.96.0 run --locked --manifest-path "$client" -- "$cap" --submit-testnet
python3 -B "$example/capture.py" "$cap" --finish
```

6. Run the offline replay above. The [workload](testnet/src/plan.rs)
   alternates which implementation runs first each round. Every method,
   including all getters, executes ten times per token. Five direct
   transfers use muxed destinations and five use plain destinations.
   Each pair uses the same arguments and signer. The [independent
   model](token_model.py) computes the expected state and events.
   Compare paired deltas for the first round and the remaining calls.

## Refresh the Rattle measurement

Keep the optimized Rust code and its original run in a separate
reference folder. Upload and deploy the new verified Rattle Wasm once,
using the same owner, recipient, spender and absolute approval expiry.
The reference must still have a live allowance of 43,999,990 units.
In a new folder, retain the two-contract settings, both public setup
responses for Rattle, `rattle.wasm`, `getNetwork.json`,
`getVersionInfo.json` and `getLatestLedger.json`. Use the same
command as above to generate `plan.jsonl` and `--plan-readback` for
`readback-plan.jsonl`. Inspect both plans.

**The two submission flags below sign and spend Testnet funds.** The
first runs 100 calls on Rattle. The second requires the completed
workload and alternates ten allowance queries per token. Set `run` to
that new folder, `reference` to the original capture and `selected`
to a new path for the comparison.

```sh
cargo +1.96.0 run --locked --manifest-path "$client" -- "$run" --submit-candidate
cargo +1.96.0 run --locked --manifest-path "$client" -- "$run" --submit-readback
python3 -B "$example/refresh.py" "$reference" "$run" "$selected"
python3 -B "$example/paired.py" "$selected"
```

`refresh.py` only reads Testnet. Run it while the 122 new transactions
are still in the latest 200 records per signing account. It selects
exact transaction hashes and records gaps in the source sequences.
The retained Rust workload and new Rattle workload ran at different
ledgers. Check the deployed hashes, matched inputs and access patterns
before interpreting a difference. The readbacks use the two live
contracts after the workload.
