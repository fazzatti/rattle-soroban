# Compare transaction simulations on a standalone network

The input is one successful fixture per ordinary contract method from
[`make test-parity`](../README.md#reuse-the-inputs-for-network-simulation).
The collector requires one entry for every callable export in
`arguments.csv`. It records any other names in `excludedNonExports`,
so a method belonging to an upgrade cannot stand in for the original.
Use a fresh Stellar Quickstart ledger. The collector checks that the
endpoint is on loopback, the passphrase is the standalone passphrase and
the network runs protocol 30. It cannot target Testnet or Mainnet.

## Choose a capture

Use [Colibri Rust and two local RPC readers](colibri/) to measure preflight
CPU and memory. The stock Quickstart reader handles setup. The second
reader exposes the existing server counters in its successful replies.
Both receive the exact same unsigned method envelopes. The change is local
to the test image, with no change to the protocol, SDK or compiler.

For a stock-only capture, either omit `PREFLIGHT_PORT` with Colibri or use
the Deno collector below. The same offline commands handle both formats.
Stock RPC 30.0.1 does not return the simulated memory counter.

## Run locally with stock RPC

Use Deno 2, Python 3.10 or newer and an official ARM64 or x86-64
Quickstart image with Core and RPC supporting protocol 30. Set
`QUICKSTART` to a pinned image on your machine. Run from the project
root. The example uses a new container with an ephemeral ledger.

```sh
docker run --rm -d --name rattle-p30-rpc -p 127.0.0.1:18000:8000 \
  "${QUICKSTART:?set a local protocol 30 image}" \
  --local --protocol-version 30 --enable core,rpc --limits testnet \
  --enable-soroban-diagnostic-events
```

Wait for the settings upgrade to finish and Friendbot to start. Check
the network settings before running the collector. The initial limits
before the upgrade can reject a Wasm as small as 2,001 bytes.

```sh
stellar network settings --rpc-url http://127.0.0.1:18000/soroban/rpc \
  --network-passphrase 'Standalone Network ; February 2017' --output json
```

Preserve the settings with the result. When comparing to a particular
Testnet configuration, compare the full resource settings with that
ledger. Check the storage target as well as the instruction and memory
limits. Quickstart presets are snapshots. An updated preset can change
the fees. The collector uses JS SDK 17.5.0 for protocol 30 XDR.

The next command funds five fresh disposable accounts and **submits**
setup operations on this local network only. They install the two
programs per contract, their initial instances and the native asset.
Signing keys exist only in memory. The measured invocations are
unsigned and **never submitted**. Use a new output directory each time.

```sh
tool=compiler/tests/parity/resources/rpc
out=target/resources/local-p30
deno run --no-config --no-lock --node-modules-dir=none \
  --allow-net=127.0.0.1:18000 --allow-read=target/parity --allow-write="$out" \
  "$tool/collect.ts" target/parity "$out" 18000
docker stop rattle-p30-rpc
```

## Verify and summarize

These commands require no RPC connection. Retain `network.json`, both
input lists, `sha256.txt`, the build and setup receipts,
`simulator.json` and `responses.jsonl`. The latter stores the unsigned
transaction envelopes, RPC results and any retries. With the companion
RPC also retain `ledgers.json` and `finished.json`. Run the audit and
summary together so the report uses the validated raw capture.

```sh
deno run --no-config --no-lock --node-modules-dir=none --cached-only \
  --allow-read="$out" --allow-write="$out/results.jsonl" \
  "$tool/audit.ts" "$out"
python3 -B "$tool/summary.py" "$out"
deno test --no-config --no-lock --node-modules-dir=none "$tool/decode.test.ts"
python3 -B "$tool/test_summary.py"
```

The audit rebuilds both envelopes with identical source, sequence,
arguments and time bounds. It checks each deployment against the input
hashes and requires the instance and expected code key in each footprint.
It selects the first same-ledger pair and checks the decoded return,
footprint, authorizations, ordered contract and system events and any
reported changes. It accounts for the different contract addresses and
program hashes in typed fields, ledger modification dates and recorded
authorization nonces. Opaque payload bytes retain their original values.
Debug messages can vary between implementations.

The [RPC](https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/simulateTransaction)
returns an instruction budget with headroom and a minimum resource fee.
The fee excludes inclusion. Read-only and read-write counts refer to
ledger keys. Memory is reported only from explicit server fields. A
stock capture can supply a cost field or a `core_metrics` diagnostic.
The [local extension](colibri/#what-the-two-readers-measure) supplies
`preflightMetrics.memoryBytes` in a paired capture. A missing field is
unavailable. Data size and the number of ledger keys cannot supply it.

The summary sums each resource for all matched calls with both measurements.
It divides the difference by the Rust total. CPU and memory have independent
weights, so improving a CPU-heavy call contributes more to CPU savings.
The memory total sums per-invocation peaks. It does not measure simultaneous
usage. `by-contract.csv` keeps the per-call means and adds the two totals and
their difference. Missing pairs stay out of both sides of that metric.
For example, saving 50 instructions on a 100-instruction call and 40
on a 400-instruction call saves 90 out of 500 instructions, or 18%.
`results.jsonl` includes the status for every selected method. A call
can fail because earlier writes, external contracts, authorizations or
time-dependent inputs from the fixture are absent on the fresh ledger.
These data describe this workload on the recorded protocol and network.
They do not predict a production traffic mix or a fee on another network.
