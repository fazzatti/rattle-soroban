# Measure Soroban preflight with Colibri Rust

Use this opt-in test on an isolated, disposable protocol 30 network.
It creates five funded local accounts, installs the native asset if
needed, uploads both Wasm files per contract and invokes their
constructors. These are real local setup transactions. The measured
method calls are unsigned simulations. No method call is submitted and
a simulated write never prepares state for the next call. The collector
accepts only explicit loopback ports and the standalone passphrase.
It requires no wallet, CLI identity, public RPC or contract changes.

## What the two readers measure

Quickstart's diagnostic setting enables **applied** Core diagnostics.
For example, `creationCore.mem_byte` describes a setup transaction.
Even with [preflight debugging enabled](https://github.com/stellar/stellar-rpc/blob/v30.0.1/cmd/stellar-rpc/internal/rpcv1/config/options.go#L428-L432),
the stock 30.0.1 [reply formatter](https://github.com/stellar/stellar-rpc/blob/v30.0.1/cmd/stellar-rpc/internal/preflight/format.go#L238-L266)
omits the CPU and memory counters that the
[preflight worker already receives](https://github.com/stellar/stellar-rpc/blob/v30.0.1/cmd/stellar-rpc/internal/preflight/preflight.go#L287-L288).
A client's memory limit describes the network ceiling.

The [companion reader](quickstart/measurements.go) exposes those two
values in successful host-function replies. For example, one `hello`
simulation produced the following fields.

```json
{"preflightMetrics":{"cpuInstructions":"128198","memoryBytes":"143283"}}
```

The fields are decimal strings. The [Soroban simulation](https://github.com/stellar/rs-soroban-env/blob/v30.0.0/soroban-simulation/src/simulation.rs#L153-L159)
meters charged memory allocations, including Wasm linear memory, and CPU
before budget adjustments. These are server-side preflight counters.
They cannot determine process RSS, wall time or exact charges at apply.
The RPC instruction budget includes headroom. The minimum resource fee
excludes the inclusion fee.

The extension requires the standalone passphrase, debug mode and
`RATTLE_RPC_PREFLIGHT_METRICS=1`. Only the response encoding changes.
The original port remains stock. Both readers follow the same local
network, with separate databases, captive Core instances and query ports.
Only the stock endpoint receives setup submissions. The extension
does not add diagnostic events or execute a second simulation inside
the server. Colibri sends the same envelope to both readers independently.

## Start a disposable network

Run from the repository root. Use Docker with adequate build space for
Go, Rust and native libraries, Rust 1.96 or compatible, Deno 2, Python
3.10 or newer, curl and jq. First prepare the inputs with
[`make test-parity`](../../README.md#reuse-the-inputs-for-network-simulation).
Use the recorded programs instead if replaying an archived capture.
The [Dockerfile](quickstart/Dockerfile) pins Quickstart and RPC and
checks the RPC source archive and worker file before changing the encoder.
The [preset](quickstart/protocol-30.json) freezes the 15 configurable
resource settings from the 2026-12-28 Testnet comparison. Any other
configuration requires a separate result.

```sh
tool=compiler/tests/parity/resources/rpc
runner="$tool/colibri"
docker build -t rattle-preflight:p30 "$runner/quickstart"
node=$(docker run --rm -d -p 127.0.0.1:18000:8000 -p 127.0.0.1:18004:8004 \
  rattle-preflight:p30 --local --protocol-version 30 --enable core,rpc \
  --limits rattle --enable-soroban-diagnostic-events)
```

Wait for the stock RPC, the local settings upgrade and Friendbot.
Use a fresh network for the baseline. The companion reads the completed
local configuration, so start it only after the first reader is ready.

```sh
rattle_rpc_ready() {
  for attempt in $(seq 1 120); do
    if curl -fsS --max-time 3 -H 'Content-Type: application/json' \
      --data '{"jsonrpc":"2.0","id":1,"method":"getHealth"}' "$1" 2>/dev/null \
      | jq -e '.result.status == "healthy"' >/dev/null; then return 0; fi
    sleep 2
  done
  return 1
}
rattle_rpc_ready http://127.0.0.1:18000/soroban/rpc &&
  docker exec -d -u stellar "$node" sh /usr/local/bin/rattle-preflight.sh &&
  rattle_rpc_ready http://127.0.0.1:18004
```

Check both endpoints before collecting. If startup fails, inspect the
container logs. The collector requires the expected RPC commit and
versions, matching network limits and fees, and a completed settings
upgrade. The initial small limits can reject a contract before upload.

## Collect and audit

```sh
mkdir -p target/resources
out="$PWD/target/resources/preflight-p30"
export CARGO_TARGET_DIR="$PWD/target/colibri-rpc"
cargo test --locked --manifest-path "$runner/Cargo.toml" --lib
QUICKSTART_PORT=18000 PREFLIGHT_PORT=18004 PARITY="$PWD/target/parity" CAPTURE="$out" \
  cargo test --locked --manifest-path "$runner/Cargo.toml" --lib -- \
  --ignored --exact quickstart --nocapture
```

The output directory must be new. Omit `PREFLIGHT_PORT` for stock-only
collection with no companion. The actual network client is
`stellar-colibri` 1.0.0 for Rust. The following commands use the Stellar
JS SDK solely for an independent offline XDR audit. Cache the pinned
dependency once, then replay with networking disabled.

```sh
deno cache --no-config --no-lock --node-modules-dir=none "$tool/audit.ts" "$tool/decode.test.ts"
deno run --no-config --no-lock --node-modules-dir=none --cached-only \
  --allow-read="$out" --allow-write="$out/results.jsonl" "$tool/audit.ts" "$out"
python3 -B "$tool/summary.py" "$out"
```

Expect one status per selected method in `results.jsonl`, a
`by-contract.csv` table and a `report.md` summary. Keep all raw capture
files. Verify `finished.json` reports zero submitted invocations.
A metered run checks the following conditions.

- Each of the four responses for one case must be from the same ledger.
  Cross-ledger attempts stay in the raw file. Both readers must return
  identical, valid historical headers for every selected sequence.
- Removing the two extra counters must recover the stock response.
  For a single recorded unsigned address authorization, a fresh nonce
  may vary only in its credential, matching temporary footprint key,
  created state key and corresponding after-image. The comparison
  preserves the address, invocation tree, ordering, fee, budget and events.
- Random results can differ independently. Any control mismatch is
  excluded. A Rust/Rattle pair also needs equal normalized results,
  footprints, auth, events and state changes to contribute. See the
  [audit rules](../README.md#verify-and-summarize).
- Meter values must fit their respective instruction and memory limits.
  Missing fields, mixed counter sources and unexpected RPC versions
  fail validation. Applied setup data never fills a missing counter.

## Measure the SEP-41 workload

The two [token builds](../../../../../../examples/sep41/README.md) can
also run on an isolated protocol-30 Quickstart with Core diagnostics
enabled, Friendbot and an RPC endpoint at `127.0.0.1:18000`. Use the
[matching ledger settings](quickstart/protocol-30.json). From the
repository root, set `out` to the build directory. Live runs use
Stellar CLI 30.1.0 at `target/sdk-tools/bin/stellar`. In a fresh checkout,
create `target` if needed and run
`bash release/toolchain.sh "$PWD/target/sdk-tools"` once to install the
pinned tools in a new directory. The first three commands below submit
to that local node.

```sh
q=compiler/tests/parity/resources/rpc/colibri/quickstart
python3 -B "$q/sep41.py" "$out/rust/sep41_oz.wasm" "$out/rattle.wasm" > "$out/full.json"
python3 -B "$q/sep41.py" "$out/rust/sep41_oz.wasm" "$out/rattle.wasm" --wide --rounds 2 > "$out/wide.json"
python3 -B "$q/allowance.py" "$out/rust/sep41_oz.wasm" "$out/rattle.wasm" --rounds 5 > "$out/grants.json"
python3 -B "$q/sep41.py" --recheck "$out/full.json" | cmp - "$out/full.json"
python3 -B "$q/sep41.py" --recheck "$out/wide.json" | cmp - "$out/wide.json"
python3 -B "$q/allowance.py" --recheck "$out/grants.json" | cmp - "$out/grants.json"
```

Expect 100 pairs in the standard run, 20 in the boxed-amount stress
test and five per state in the allowance test. Each run uses new
disposable accounts. Only the first two alternate all ten methods.
The reports use applied Core diagnostics from `getTransaction`. Never
mix a simulation budget or a stress workload into the reported averages.
Replay checks the recorded XDR, events, footprints, writes and lifetimes
offline. Successful `cmp` commands print nothing. For replay outside the
checkout set `STELLAR_CLI` to the absolute path of Stellar CLI 30.1.0.
Live runs always use the executable under `target/sdk-tools/bin`.

## Compare a smaller Rust stack

The default Rust build can reserve 16 or 17 initial Wasm pages.
Repeat the comparison with a separate set of Rust guests, keeping
the original Rattle programs and inputs. This experiment changes the
linker's stack reservation and may change code generation. It makes
no safety guarantee about stack depth on untested paths. Use the same
toolchain as the baseline. Run this block in Bash.

```bash
set -e
small=$(mktemp -d "$PWD/target/resources/rust-stack.XXXXXXXX")
(
  export CARGO_TARGET_DIR="$small/cargo"
  export CARGO_BUILD_RUSTFLAGS='-C link-arg=-zstack-size=32768'
  manifest=compiler/tests/parity/Cargo.toml
  info=compiler/tests/parity/resources/build_info.py
  python3 -B "$info" start "$small" "$manifest"
  mkdir "$small/rust"
  stellar contract build --locked --optimize=true --manifest-path "$manifest" --out-dir "$small/rust"
  while read -r name source; do
    stellar contract build --locked --optimize=true --package "example-$name" \
      --manifest-path compiler/tests/host/Cargo.toml --out-dir "$small/rust"
  done < compiler/tests/host/public.tsv
  python3 -B "$info" finish "$small" "$manifest"
  cp -R target/parity/rattle "$small/"
  cp target/parity/{arguments.csv,compiler.sha256,pairs.tsv,rpc-inputs.tsv} "$small/"
  (cd "$small" && shasum -a 256 rust/*.wasm rattle/*.wasm > sha256.txt)
)
out="$small/run"
QUICKSTART_PORT=18000 PREFLIGHT_PORT=18004 PARITY="$small" CAPTURE="$out" \
  cargo test --locked --manifest-path "$runner/Cargo.toml" --lib -- \
  --ignored --exact quickstart --nocapture
```

Run the offline audit and summary again with the new `out`. Compare
the matched method identities before comparing resource totals. Keep each
stack configuration separate. When finished with this disposable
network, stop only the container ID saved above.

```sh
docker stop "$node"
```
