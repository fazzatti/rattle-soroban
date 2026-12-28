# Compare Soroban resources

The harness runs optimized Rust SDK Wasm and directly compiled Wasm on
the same inputs, in separate local hosts. The build and comparison gates
check the contract interface, execution, ledger effects and declared
verification obligations. This tool analyzes their completed reports.
This local report uses no RPC connection. For a network comparison,
use the [standalone RPC runner](rpc/). It installs both programs on
a fresh local network and keeps measured invocations unsigned.

A measured call compares two active program hashes against the expected
modules and checks the simulated requests before execution results are
recorded. The host runs each simulation from the corresponding pre-call
state. In the delegated account comparisons both hosts call the same
[optimized Rust SDK companion](../../host/support/delegate/src/lib.rs).
An independently rebuilt Rattle helper here would let the candidate
compiler change the reference. The suite checks the companion digest
before and after execution. The report binds its bytes to the reference
and rejects a different build. Rebuild both inputs to compare with a
run that predates the shared companion. It contributes to the enclosing
call and has no separate installation row.

The compatibility fixture registers the companion code after all
measured calls to the original exports. Otherwise changing one compiler's
code hash can change the other host’s lookup order and its CPU charge.
The upgrade tests exercise four shared replacement calls in both
`parity` and `migration`, plus four others in `stellar`. Those lifecycle
checks produce no benchmark rows. For `__check_auth` the
unit of work is the outer invocation. A failure can precede callback dispatch.

The signed-call fixtures start the first invocation on a fresh SDK host
loaded from that side's ledger snapshot. The upgrade fixtures also use
fresh hosts for shared replacement code, except for the compatibility
fixture with both code keys described above. The suite checks the full
state, event history and authorization history before reopening, then
requires an exact ledger round trip on each side. The next invocation
sets its own authorization mode. A second use of a signed entry stays
on the same host so a consumed nonce cannot disappear.

This boundary matters even when both guests call the same Rust code.
The SDK loads a snapshot lazily, but the host computes the initial rent
from entries already in its in-memory map. A first read of existing code
would otherwise look like new rent, even on a rejected call. The harness
loads existing entries from the simulated footprint before measuring the
direct invocation. It checks their exact values and TTLs, checks that
the ledger is unchanged and lets the SDK reset the footprint and budget.
Signed calls must agree with simulation on the number of rent bumps in
each storage class. A rejected read without a write must pay zero rent.

A recording host keeps previously touched ledger keys in a sorted map.
Looking up an unrelated contract can cost more comparisons depending
on where a previous code hash sorts. The rejected argument that never
enters the account must have the same complete metering tree on both
sides. Shared replacements also require equal resources. The other
paired calls keep their per-invocation upper bounds. Repeat both sides
of any comparison whose earlier run used a different host setup.

## Reuse the inputs for network simulation

`make test-parity` saves `target/parity/rpc-inputs.tsv` for the direct
guest pairs. Each row gives a contract, method, request SHA-256 and
one hex-encoded `ScVal` XDR per argument. For each ordinary export the
runner selects the lowest request digest among successful paired calls
with a successful recording simulation. Both source trees must produce
the same rows. The [selection check](rpc/select.ts) requires the callable
methods and arities from `arguments.csv`. It excludes callbacks such as
`__check_auth` and any names from a replacement program that are absent
from the original interface. Inputs refer to test fixtures. An
invocation that needs earlier writes or other contracts may fail on a
fresh network. Count that failure separately.

These inputs carry no local measurements. For a network comparison use
only the paired RPC responses. Keep uploads and construction separate
from calls, require the same ledger and matching outcomes, and record
omitted fields as unavailable. An RPC instruction estimate includes
budget headroom. A footprint entry count cannot measure memory in bytes.
The [Colibri Rust comparison](rpc/colibri/) reads CPU and memory from an
opt-in, standalone RPC build and checks the ordinary response against
the original service. Record both guests' initial memory pages. The
[smaller Rust stack comparison](rpc/colibri/#compare-a-smaller-rust-stack)
isolates the impact of the default stack on this workload.

## Run a comparison

Use the [pinned toolchain](../README.md#run-the-suite) and Python 3.10
or newer. Run the commands below from the repository root.

### Reproduce the strict benchmark

```sh
BENCHMARK_OUT=target/resources/first make benchmark-strict

# Compare a later compiler with the first invocation archive
BENCHMARK_BEFORE=target/resources/first/calls \
BENCHMARK_OUT=target/resources/second make benchmark-strict
```

Each run needs a new output directory. Omit `BENCHMARK_OUT` to get a fresh
`target/resources/strict.*`. Keep the terminal log with the reports.
The target runs `test-parity`, `test-stellar`, `test-sdk`, `test-integers`
and `test-conversions` in order. Parity also produces the migration suite.
It stops on a failed runner so an earlier successful output cannot fill
that slot. It then runs the invocation report with `--check-budget` and
`--require-build-info`, followed by a separate first-upload simulation
of the archived modules. Open `calls/report.md` and `uploads/report.md`.
A per-call CPU or memory regression can already fail a guest runner.
Once every runner passes, a miss in the 43-field invocation check still
produces both reports and returns failure. An invalid comparison stops
before uploads. Set `BENCHMARK_BEFORE` to a previous
invocation report, including an older format 5 control directory. Both
steps receive it as `--before`.

The SDK toolchain defaults to Rust 1.96.0. The target inherits `SDK_TOOLCHAIN`,
`RATTLE`, the runners’ Cargo cache settings and `RATTLE_PARITY_COMPACT`.
The first run may fetch dependencies. With the toolchains, Cargo sources
and prover already cached, use the pinned Stellar examples checkout for
an offline comparison.

```sh
CARGO_NET_OFFLINE=true STELLAR_EXAMPLES="$PWD/target/stellar/sources" make benchmark-strict
```

In offline mode the target looks for the examples at that location when
`STELLAR_EXAMPLES` is unset. It requires either a current `target/prover/ready`
or `RATTLE_DOWNLOADS` pointing to the local prover inputs. The runners still
verify the pinned source and archive checksums.

### Analyze individual suites

For a smaller comparison, start with the pace workspace.

```sh
SDK_TOOLCHAIN=1.96.0 make test-sdk
python3 -B compiler/tests/parity/resources/report.py --suite pace
```

The command prints a new directory under `target/resources/` containing
`report.md`, `explore.html`, CSV tables, a manifest and copies of the measured Wasm and
input reports. The pace suite has four module pairs and 1,072 invocations.
`rank` and `sort` compare two Rust algorithms against the same annotated
Rattle guest. `port-rank` and `port-sort` compare each Rust algorithm
against its own mechanically migrated code. A smaller module can still
execute more instructions. Compare `sections.csv` with `charges.csv`.

Open `explore.html` directly in a browser to filter the comparison offline.
Select **Pace algorithms**, **Invocation · CPU instructions** and enter
`port-sort.middle`. The counts and totals include all matching calls.
**Higher calls** counts individual increases even if the total fell.
Choose a simulation field to inspect the same inputs on their recording
or enforcing paths. Choose a Wasm section for module pairs or a host cost
field under **SDK after checks** or **Simulated host** for totals by cost type.
Under **Inspect a host cost**, choose `WasmInsnExec` for a breakdown of
the selected meter by method. Each
row covers all calls on a matching host path, including those with no
charge. Only paths where that cost occurred on at least one side in either
run appear. The top counts compare paths. For invocation measures they
compare calls. The call-path filter works on both breakdowns. A delta
is the current Rattle value minus the reference.
With `--before`, the last column compares it against the earlier Rattle run.
The report uses integer totals and loads no outside assets.

Run all suites before a compiler change and repeat the same commands
afterward. Use a fresh directory name on each run.

```sh
export SDK_TOOLCHAIN=1.96.0
make test-parity test-stellar test-sdk test-integers test-conversions
python3 -B compiler/tests/parity/resources/report.py --out target/resources/before

# After rebuilding the compiler and repeating the comparison gates
make test-parity test-stellar test-sdk test-integers test-conversions
python3 -B compiler/tests/parity/resources/report.py --before target/resources/before --out target/resources/after
```

The **Invocation budget** table in `report.md` always shows the number of
calls above Rust in each suite, whether strict enforcement was requested
and whether the selected suites would pass. Each call counts once if any
of the 43 invocation, simulation or fee fields rose, even when others fell.
The comparison is against Rust even with `--before`.

Add `--check-budget` to either report command to enforce this limit. One
increase fails the command after it saves the evidence. Look up the
method and higher fields in `tradeoffs.csv`. The `invocation_budget` entry
in `manifest.json` records `requested`, `fields`, `would_pass` and a `suites`
map with `calls`, `calls_above_rust` and `would_pass` for each suite.
Older format 5 archives without this entry still work as baselines.
The two post-check diagnostics, Wasm size and first upload costs are
reported separately and do not decide this check.

`make resources` reads all completed reports and chooses a fresh
destination. To analyze a subset, pass `--suite` once per comparison.

| Suite | Inputs | Meaning |
| --- | --- | --- |
| `parity` | `target/parity` | Annotated examples and paired SDK contracts |
| `migration` | `target/parity/migrated` | Same Rust workloads against generated sources |
| `stellar` | `target/stellar/latest` | Upstream Stellar examples that passed both proof stages |
| `pace` | `examples/pace/out` | Algorithm comparison and migrations |
| `integers` | `target/integer-methods` | Primitive methods and their boundary cases |
| `conversions` | `target/conversion-methods` | SDK conversions, operations, formatting and handled conversion failures |

Keep the six populations separate. Counting the migration row as an
additional application would double the weight of the same inputs.
The generated suites emphasize arithmetic and conversion boundaries.
They do not model network traffic or a production mix of calls.
Constructor setup and the separate malformed-input simulations do not
contribute to the paired-call denominator.

## Simulate the first upload of each module

Size affects initial installation and future rent in different ways.
After the comparisons above, use the same SDK test host and the archived
Wasm files to simulate installation. This is a separate step because it
requires Cargo and the SDK test workspace. Run it locally from the
repository root.

```sh
python3 -B compiler/tests/parity/resources/uploads.py target/resources/before --out target/resources/install-before
python3 -B compiler/tests/parity/resources/uploads.py target/resources/after --before target/resources/before --out target/resources/install-after
```

The [host test](upload.rs) runs `UploadContractWasm` in recording mode with
an empty in-memory ledger for each module, starting at sequence 100. It
checks the returned digest, code entry, footprint, exact stored bytes and
initial 4,096-ledger lifetime. There is no RPC request, deployed instance,
constructor or live transaction. A production upload can find existing
code, use different settings or pay other fees.

Open `explore.html` in the installation directory and switch between
**Calls** and **First upload**. Choose **Code rent · Charged size · bytes**
and search for `leases` in **Paired contracts**. One module contributes to
each side. Select **Parsed cost in bytes · Functions** to see how much
of the parsed module cost came from its function count. The count itself
appears under **Wasm counts**. No call is added to the upload totals.

### Why can a larger file cost less to store?

The host charges rent on both the encoded module and an estimate of
its parsed representation. For example, the compiler can remove three
functions that each return a constant. It puts the cheapest word at its
call sites and stores two frequently used words in immutable globals.
The first change can add bytes to the file. The three omitted functions
can save more than that in parsed cost.

The [placement pass](../../../src/soroban/backend/inline/literals.rs)
estimates up to 24 additional bytes per word placed directly at its
uses. It chooses at most two globals for each such word. In the pinned
30.0.1 host, three functions cost `3 × 7556 / 128` CPU units to
instantiate and two globals cost `2 × 10711 / 128`, before rounding.
Every invocation pays this component even when it never reads a
constant. The report measures the entire operation, including costs
that the estimate omits. Check **Calls**, **First upload** and
**Wasm counts** together when changing the pass or the host version.

### When does lower call CPU recover a larger upload?

Under **First upload**, select **CPU instructions** and a contract.
The calculator models one upload followed by a whole number of calls
at that contract’s observed mix of methods, outcomes and authorization
modes. Change **Calls after upload** to see the projected totals. The
two bars represent just the selected contract. The table below still
compares first uploads. A filter on the contract name applies to both.

The `cpu-crossover.csv` file uses the same inputs. For `n` measured calls,
`U` simulated upload CPU and `S` summed simulated call CPU, the projection
at `k` calls is `U + k × S / n`. The comparison multiplies by `n` before
rounding. For instance, 100 extra CPU instructions at upload and a saving
of 30 over four calls require 14 average calls to break even. The counts
apply to CPU alone. This marginal estimate assumes a stable mix, a fresh
upload of the selected module and companion contracts already installed.
For example, a vault call includes CPU spent in its token and policy
contracts, while the projection charges only the vault upload. It excludes
constructor work, code reuse, rent, fees and memory.

`at_or_below_rust` describes the range where Rattle uses at most as much
simulated CPU as Rust. Both endpoints are inclusive. `from` gives the
first such count. `through` gives the last when Rust gains the advantage
over time. `always` includes zero calls, `equal` means the totals always
tie, `never` means Rust always uses less and `unmeasured` means there is
no observed call mix. A blank upper limit on `from`, `always` or `equal`
is open ended. No projection enters the measured budget checks.

The combined explorer requires a call report with a recorded explorer
digest and the same baseline selection as the installation run. It checks
the digest, module list and current and previous sizes, then renders a new
page. The call report stays unchanged. With an older format 5 report or
different baseline selection, use the standalone installation tables.

Open `report.md` in the new directory. For individual contracts, filter
`modules.csv` on `guest`. Read the fields in this order.

1. Compare `wasm_bytes` with `code_xdr_bytes`. The latter includes the
   ledger entry and the encoded code-cost inputs.
2. Compare `code_vm_bytes`, the cost of the parsed module in rent units.
   The pinned host prices ten inputs, including the number of Wasm
   instructions, functions, imports and bytes of data. Look for `n_` rows
   to see the counts. The `vm_` rows attribute the parsed cost to each
   input and a fixed base. The [checker](uploads.py) recomputes the terms
   with the SDK host's fixed-point weights and requires the sum to agree.
3. Add `code_xdr_bytes` and `code_vm_bytes` to get
   `simulation_code_rent_bytes`. A 16-byte reduction in the serialized
   entry and a 50-byte increase in parsed cost raises rent size by 34
   bytes. Multiply by `lifetime_ledgers` in `uploads.csv` for initial
   ledger-bytes. Prices and discounts apply separately.
4. Compare `simulation_cpu` and `simulation_memory` for the upload. These
   measurements cover the installation alone. They must stay separate
   from per-call costs. A module can be installed once and invoked often.

The checker binds both raw tables to the source manifests and rejects
changed Rust modules on `--before`. It repeats both workloads on the same
installed host. Identical modules must produce identical observations.
The host's [per-invocation resource limits](../README.md#what-must-agree)
and the cost of a subsequent extension are checked on the invocation
path. The upload simulation has its own default host budget.

## Identify the measured path

Each row of `invocations.csv`, `integers.csv` or `conversions.csv` represents
one direct call and one simulation on **each** guest. The host checks
Rust against Rattle separately for those two execution paths. The
following fields describe the paths shared by the two guests.

| Field | Meaning |
| --- | --- |
| `request_sha256` | Host-function XDR, authorization mode and ordered supplied approvals. |
| `ledger_sha256` | Ledger header, sorted pre-call entries and their expiration ledgers. The two guests must start from equivalent state. |
| `success` | Direct host success or rejection. A rejected call can still have a metered write footprint. |
| `converted` | In the conversions suite this replaces `success`. Both values mean host success. A false value denotes a handled conversion failure. |
| `auth_mode` | Simulation uses `recording` to discover required approvals or `enforcing` to check supplied credentials, including an explicitly empty set. |
| `simulation_success` | The outcome returned by the simulation. A successful direct call requires a successful simulation. |

For example, the pace fixture attempts a write before granting approval.
The direct host can reject that call while simulation records a required
approval and continues successfully. The simulated writes, events and
return bytes then describe that successful path. The direct ledger
remains unchanged. A failed simulation can report attempted accesses in
its footprint, with zero written bytes, committed events, output bytes
and TTL changes.

The SDK reports 12 direct invocation counters and nine local fee fields.
Two more fields track cumulative Wasm allocation in each top-level
budget. `wasm_alloc_bytes` is the direct total.
`simulation_wasm_alloc_bytes` is the corresponding simulation total.
They include permitted initial memory and growth in child VMs.
A later refund does not reduce this counter. The simulation contributes 11 counters
for the indicated authorization setting, plus nine rent measurements.
In enforcing mode `simulation_auth_entries` counts supplied entries,
including any that went unused. `simulation_output_bytes` includes
the encoded return value and emitted events. Direct `event_bytes` covers
just emitted events. The SDK's `fee_total` sums its eight components
for the direct call using a fixed schedule with a conservative rent rate.
Its `fee_disk_read_entries` calculation includes write entries, so a
nonzero estimate can accompany zero disk reads. The estimate excludes
return-value size, transaction bandwidth, history and inclusion fees.

Two diagnostics, `sdk_cpu` and `sdk_memory`, capture the CPU and memory
peak of the entire SDK test host budget at the return from `try_call`.
In soroban-env-host 30.0.1, `InvocationMeter::pop_invocation` saves the
invocation resources first. `InvocationResources::verify_limits` then
iterates the footprint and serializes ledger keys and entries to check
their sizes. Its overhead can vary with the contract code. Subtract
`cpu` from `sdk_cpu` to see the difference between the two observations.
Keep the SDK checks enabled. Fees use `cpu`. Use `memory` for the
invocation's peak. Per-cost attribution is available for the larger SDK
test budget and the separate transaction simulation.

The [simulation rent breakdown](../tests/simulation/rent.rs) uses the
pinned host’s `extract_rent_changes` before the ledger comparison replaces
the initial code identities. Compare `simulation_code_rent_ledger_bytes`
for the `leases` example. An extension by 50 ledgers on a code entry with
a rent size of 8,000 bytes contributes 400,000 ledger-bytes. The file may
be much smaller because rent includes the memory cost of the parsed Wasm.

There are three measurements each for code, persistent data and temporary
data. `entries` counts extended or growing entries. `bytes` sums their
full new sizes for rent, including the unchanged size on a read-only
extension. `ledger_bytes` multiplies the extension by the new size and
adds positive size growth over the prepaid ledgers. Five bytes of growth
with 10 prepaid ledgers and no extension contributes 50 ledger-bytes.
Deletions and no-ops contribute zero. These raw quantities precede discounts
and prices. Keep them separate from the direct SDK fee estimate, especially
when simulation succeeds after a direct rejection.

The [fee check](fees.py) independently recomputes each component and the
total from each guest's direct counters using the pinned SDK rates. It
covers rounding and saturation, write entries included in the read
charge, and the separate TTL write charges for both kinds of rent.
Offsetting component errors still fail. To recheck a completed report,
run the following command from the repository root.

```sh
python3 -B compiler/tests/parity/resources/fees.py target/resources/before
```

## Read the report

- **`summary.csv`** has all [43 fields](../README.md#read-resource-measurements),
  two test-host diagnostics and Wasm bytes. It separates successful calls, host rejections and
  handled conversion failures. `lower`, `equal` and `higher` count individual
  calls against Rust, or module pairs for Wasm size. `worst_increase`
  gives the largest positive difference on a single observation.
- **`outcomes.csv`** splits the same 45 counters by `direct_outcome`
  (`success`, `handled` or `rejection`), `auth_mode` and
  `simulation_outcome` (`success` or `rejection`). Filter on a single
  metric and sum its `samples` within one suite to recover its call
  count. The Markdown table shows the same split for simulation CPU.
- **`distribution.csv`** lists nearest-rank P50, P90, P95, P99 and maximum
  values by measure and direct outcome. The `delta` series ranks each
  paired difference independently. A positive P95 means some calls cost
  more with Rattle. Subtracting the two P95 values would compare calls
  that could have different inputs.
- **`contracts.csv` and `methods.csv`** break down each workload. The
  latter also groups by outcome. `percent_saved` uses the sum of the Rust
  and Rattle measurements within that group. It is blank for a zero
  denominator. `rust_peak` and `rattle_peak` are each side's largest
  observation. For memory, the sum of the peaks counts every call.
- **`subcalls.csv`** keeps the 12 direct counters for nested calls separate
  by root guest, method, root outcome, depth and callee. The host tracks net
  changes, so a child that shrinks a write can have a negative byte count.
  Savings percentages are blank for a nonpositive reference. A parent
  includes its children. Adding costs across depths would count work twice.
  Nested `memory` is the increase in the root high-water mark while the
  child runs. It can be zero after a sibling used more memory.
  In the raw file, `invocation` is the one-based data row of `invocations.csv`
  in that archive. Path `0.1` is the second child of the first nested call.
  The callee is the percent-escaped invocation label from the pinned host.
  The harness compares typed invocation identities and child counts first.
  `success` describes the root. A child can fail and be handled by its caller.
  Use the raw `invocation` row number to look up the root's simulation
  mode and outcome in that same archive.
- **`tradeoffs.csv`** compares the 43 fields jointly on each call.
  `lower` means at least one measurement fell and none rose. `higher`
  means at least one rose and none fell. `equal` means all 43 matched.
  The two test-host diagnostics never determine that outcome.
  `mixed` includes a saving on CPU and an increase in rent on one call.
  Grouped rows name the fields that moved together. This comparison keeps
  host cost types and file size separate and gives no metric a weight.
- **`memory.csv`** compares the initial and maximum linear-memory pages
  of each validated module. A Wasm32 page is 65,536 bytes. `origin`
  distinguishes no memory, defined memory and an imported memory. A
  blank maximum means no maximum was declared. An initial size of zero
  is different from an absent memory. Section or import bytes already
  contribute to Wasm file size. Initial pages can affect host allocation
  charges. They are distinct from measured invocation memory.
- **`sections.csv`** divides the actual bytes into code, initialized
  data, imports, custom sections including the contract spec, and the
  remaining sections and module header. A section includes its length
  prefix. Compare the `bytes` row with the sum of those five categories.
- **`charges.csv`** isolates CPU and cumulative memory charges
  by cost type. It also contains iterations and inputs. The `meter` column
  distinguishes `sdk` and `simulation`. SDK counters are copied at
  the end of the SDK invocation before XDR conversion and state checks. Compare
  `WasmInsnExec` with VM setup and host calls. High savings at instantiation
  can mask an expensive contract body. See the per-method `costs.csv`
  inside each suite archive for the underlying counters.
- **`method_charges.csv`** gives the cost types per method, direct host
  outcome, simulation outcome and authorization mode. Sort `delta_cpu`
  descending to find increased execution costs even for a method with
  lower total CPU. Compare `change_cpu` with the previous Rattle build.
  A cost that disappeared entirely still has a row with a zero charge.
- **`charges_by_outcome.csv`** separates each cost type by the direct
  host outcome, simulation authorization mode and simulation outcome.
  Here the direct host's `success` includes handled conversions, matching
  the host profiler. Every cost type repeats its group's `calls` count,
  including calls with zero charge for that type. Sum CPU across cost types
  separately for each meter to reconcile with `sdk_cpu` or `simulation_cpu`. Memory charges
  accumulate across allocations, while `simulation_memory` measures the
  peak. The two percentage columns use each cost type's Rust total.
  A blank percentage means zero Rust cost.

A positive `change` means the new Rattle output costs more than the prior
one. The reporter checks Wasm digests, byte counts, fee sums and recorded
CPU. It rejects a baseline with different Rust modules, request or case
identifiers, authorization modes, either outcome, reference measurements
or reference cost totals.
Inputs and outcomes are compared as multisets because independent tests
can finish in any order. The reporter never pairs two runs by line number.
Each request is paired with a separate [pre-call ledger digest](../tests/simulation.rs).
For example, retrying the same withdrawal after a deposit produces the
same request digest and a different ledger digest. The latter covers
protocol, ledger sequence and time, network, reserve, TTL settings,
keys, XDR entries and expiration ledgers. It uses the host comparison's
normalization of each registered original program, preserving its position
and lifetime, instance storage and replacement code. Both guests must
agree on the digest. Neither digest includes off-ledger test harness
state. The manifest separately binds the reference Wasm.

With `--before`, `changes.csv` also shows differences from the previous
compiler by method, outcome and resource. Sort by `worst_increase` to spot
an expensive path even when the total fell. Use `request_sha256`, `ledger_sha256` and
the case number, where present, to find that input in the archived tables.
For example, a CPU change from 60 to 52 on one call and from 52 to 60 on
another leaves the total unchanged but gives one increase of eight.

Within a group of identical requests, ledgers, cases, outcomes and Rust measurements,
the report compares the sorted costs for each resource independently. Two
such observations with CPU costs 60 and 52 followed by 51 and 61 have a
maximum increase of one by rank. Both count as `repeated`. A rank does
not establish which transaction changed. Refer to the original inputs
before drawing conclusions about a specific path.

Report format 5 requires a compiler digest, pre-call ledger digest,
explicit authorization mode, simulation outcome, both allocation counters,
nine simulation rent fields, two SDK diagnostic counters and charges for both meters. Rebuild both sets of inputs for
`--before` if either predates these fields. A cost type cannot charge a
side with zero iterations. Cumulative memory charges must cover the sum
of peaks for each meter in each group.

Each suite hashes the Rattle command file before and after its run and
stores `compiler.sha256`. If you use a wrapper, that identifies the wrapper.
Use the executable directly when comparing two compiler builds. The
report refuses missing or different compiler hashes within a run.
Compare different compiler builds across complete format 5 reports
with `--before`.

Fresh runners save `build.json` with the rustc, Cargo and Stellar CLI
versions, Wasm target, release profile and locked, optimized build options.
Each receipt covers the guest and host workspace manifests and resolved
lockfiles by SHA-256. It also hashes selected Rust flags, compiler and
linker overrides and release-profile environment settings. See the
[allowlist](build_info.py). Receipts omit local paths, raw flags and
unrelated environment variables. They do not reconstruct hidden wrapper
options or Cargo configuration. The archive hashes the receipt alongside
the measurements.

Within one report, all suites must share the same tools, host inputs
and overrides. Parity and migration also share one guest workspace.
`--require-build-info` requires receipts for every current suite.
An older report without receipts remains comparable when the recorded
Rust bytes, requests, states, outcomes, measurements and host costs match
exactly. When both sides have receipts, `--check-budget --before` also
requires matching reference builds for each suite.

The reporter writes `manifest.json` before enforcing the invocation budget.
Check `invocation_budget.requested` and `invocation_budget.would_pass`
to distinguish a successful strict check from a saved comparison.
The manifest detects accidental changes to archived measurements.
Its hashes cannot authenticate an
untrusted report. Keep the associated test logs as evidence that all
gates passed for that build. After a failed build the runners keep the
last successful reports, which can describe an earlier compiler.

Run `python3 -B compiler/tests/parity/resources/test_report.py` for small
positive and negative tests, including a faster total hiding a cost
increase on one input, recording after direct rejection and charges
attributed to the wrong simulation outcome. The [workflow tests](test_build_info.py)
exercise the strict runner with local stand-ins. Use `make test-release`
to run both sets with the separate fee, upload and Wasm page checks.
