#!/usr/bin/env python3
"""Compare costs of equal Soroban calls and preserve the checked inputs."""

import argparse
import csv
import json
import re
import shutil
import sys
import tempfile
from contextlib import ExitStack
from pathlib import Path

import build_info
import explore
from fees import verify_suite
from changes import compare_inputs
from distribution import Distribution, RANKS
from nested import children
from observations import (
    COSTS, DIRECT, FORMAT, METRICS, SDK_CHECKED, SUITES, Group, Metric, aggregate, calls, check, columns,
    host_outcome, modules, profile, sha, sheets,
)


ROOT = Path(__file__).resolve().parents[4]
CATEGORIES = ["bytes", "code", "data", "imports", "custom", "other"]
HEADLINE = ["cpu", "memory", "wasm_alloc_bytes", "simulation_cpu", "simulation_memory",
            "simulation_wasm_alloc_bytes", "fee_total"]
COUNTS = list(Metric.__dataclass_fields__)
BUDGET_FIELDS = len(METRICS) - len(SDK_CHECKED)
MEMORY = ["origin", "initial_pages", "initial_bytes", "maximum_pages", "memory_section_bytes",
          "import_entry_bytes"]


def memory_fields(memory):
    if memory.initial_pages is None:
        return ["absent", "", "", "", 0, 0]
    return ["imported" if memory.imported else "defined", memory.initial_pages,
            memory.initial_bytes, memory.maximum_pages, memory.memory_section_bytes,
            memory.import_entry_bytes]


def initial_range(files, side):
    pages = [pair[side]["memory"].initial_pages or 0 for pair in files.values()]
    return f"{min(pages)}–{max(pages)}" if min(pages) != max(pages) else str(pages[0])


def percent(rust, rattle):
    if rust <= 0:
        return ""
    return f"{100 * (rust - rattle) / rust:.3f}"


def comparison(metric, old=None):
    return [*(getattr(metric, k) for k in COUNTS),
            percent(metric.rust, metric.rattle),
            "" if old is None else old,
            "" if old is None else metric.rattle - old]


class Tables:
    def __init__(self, output, stack, paired):
        def table(file, header):
            stream = stack.enter_context((output / (file + ".csv")).open("x", newline=""))
            writer = csv.writer(stream, lineterminator="\n")
            writer.writerow(header)
            return writer

        outcomes = ["suite", "direct_outcome", "auth_mode", "simulation_outcome"]
        for file, keys in (
            ("summary", ["suite", "outcome"]),
            ("outcomes", outcomes),
            ("contracts", ["suite", "guest"]),
            ("methods", ["suite", "guest", "method", "outcome"]),
            ("subcalls", ["suite", "guest", "method", "root_outcome", "depth", "callee"]),
        ):
            header = keys + ["metric", "samples"] + COUNTS
            header += ["percent_saved", "previous_rattle", "change"]
            setattr(self, file, table(file, header))
        if paired:
            self.changes = table("changes", [
                "suite", "guest", "method", "outcome", "metric", "samples", "repeated",
                "previous_rattle", "rattle", "change", "lower", "equal", "higher",
                "worst_increase", "request_sha256", "ledger_sha256", "case",
            ])
        self.tradeoffs = table("tradeoffs", ["suite", "guest", "method"] + outcomes[1:]
                               + ["result", "lower_fields", "higher_fields", "calls"])
        self.distribution = table(
            "distribution", ["suite", "outcome", "metric", "series", "samples"]
            + [f"p{r}" for r in RANKS])
        self.method_charges = table(
            "method_charges", ["suite", "guest", "method"] + outcomes[1:]
            + ["meter", "cost_type", "calls"] + columns(COSTS)
            + ["delta_cpu", "delta_memory", "previous_rattle_cpu", "change_cpu"])
        self.charges = table("charges", ["suite", "meter", "cost_type"] + columns(COSTS)
                             + ["previous_rattle_cpu", "change_cpu"])
        self.charges_by_outcome = table(
            "charges_by_outcome", outcomes + ["meter", "cost_type", "calls"] + columns(COSTS)
            + ["percent_cpu_saved", "percent_memory_saved", "previous_rattle_cpu", "change_cpu"])
        self.memory = table("memory", ["suite", "guest"] + columns(MEMORY) +
                            ["previous_rattle_initial_pages", "change_pages"])
        self.sections = table("sections", ["suite", "guest", "section", "rust", "rattle",
                                            "percent_saved", "previous_rattle", "change"])


def measurements(table, key, group, prior, metrics=METRICS):
    for field in metrics:
        old = prior.metrics[field].rattle if prior is not None else None
        table.writerow([*key, field, group.calls, *comparison(group.metrics[field], old)])


def delegate_inputs(name, files):
    guest = {"parity": "account", "migration": "account", "stellar": "modular_account"}.get(name)
    return {"support/support_delegate.wasm", "support/sha256.txt"} if guest in files else set()


def delegate_digest(name, files, path):
    if not delegate_inputs(name, files):
        return None
    # Companion code executes in both hosts, including the Rust baseline.
    # Its cost belongs to the enclosing call. No separate benchmark row.
    root = path / "support"
    module = root / "support_delegate.wasm"
    receipt = root / "sha256.txt"
    check(module.is_file() and receipt.is_file(),
          f"{name}: missing shared Rust delegate. Rerun the paired suite.")
    digest = sha(module.read_bytes())
    check(receipt.read_text().strip() == f"{digest}  {module.name}", f"{name}: delegate changed")
    return digest


class Suite:
    def __init__(self, name, path, paired=False):
        self.name = name
        self.path = path
        self.files = modules(name, path)
        build = path / build_info.FILE
        self.build = build_info.read(build) if build.exists() else None
        self.delegate = delegate_digest(name, self.files, path)
        compiler = path / "compiler.sha256"
        check(compiler.is_file(), f"{name}: missing compiler digest")
        self.compiler = compiler.read_text().strip()
        check(re.fullmatch("[0-9a-f]{64}", self.compiler), f"{name}: invalid compiler digest")
        self.samples = {} if paired else None
        self.distribution = Distribution()
        detail, self.requests, parents = calls(name, path, self.samples, self.distribution)
        # Recompute all components using pinned rates on both sides.
        # This also applies to every archived baseline before comparison.
        verify_suite(name, path)
        self.observed = detail
        self.children, self.rust_children = children(path, parents) if parents else ({}, None)
        self.charges, self.split_charges, self.method_charges, self.rust_charges = profile(
            path, detail)
        self.calls_by_path = aggregate(detail, lambda g, m, direct, mode, sim:
                                       (g, m, host_outcome(direct), mode, sim))
        # Preserve the established direct-outcome tables. Compare each
        # profile against the finer partition before summing any groups.
        self.groups = aggregate(detail, lambda guest, method, direct, *_: (guest, method, direct))
        self.pairs = aggregate(detail, lambda guest, method, direct, mode, simulated:
                               (direct, mode, simulated))
        self.host_pairs = aggregate(self.pairs, lambda direct, *rest: (host_outcome(direct), *rest))
        self.guests = aggregate(self.groups, lambda guest, method, outcome: guest)
        check(set(self.guests) == set(self.files), f"{name}: missing or extra workload guests")
        self.outcomes = aggregate(self.groups, lambda guest, method, outcome: outcome)
        self.total = Group()
        for group in self.guests.values():
            self.total.combine(group)
        self.outcomes["all"] = self.total
        self.sizes = Metric()
        for pair in self.files.values():
            self.sizes.add(pair["rust"]["bytes"], pair["rattle"]["bytes"])

    def reference(self):
        return {
            "modules": {k: v["rust"]["digest"] for k, v in self.files.items()},
            **({"delegate": self.delegate} if self.delegate else {}),
            "calls": self.requests,
            "charges": self.rust_charges,
            "children": self.rust_children,
        }

    def match(self, baseline):
        prior = baseline.reference()
        for what, value in self.reference().items():
            check(what in prior and value == prior[what],
                  f"{self.name}: Rust reference {what} changed. Rebuild both runs on matching inputs.")

    def tables(self, tables, old):
        name = self.name
        self.distribution.report(name, tables.distribution, self.outcomes)
        self.distribution.tradeoffs(name, tables.tradeoffs, self.observed)
        old_size = old.sizes.rattle if old else None
        tables.summary.writerow([name, "all", "wasm_bytes", len(self.files),
                                 *comparison(self.sizes, old_size)])
        for outcome, group in sorted(self.outcomes.items()):
            measurements(tables.summary, [name, outcome], group,
                         old.outcomes[outcome] if old else None)
        for key, group in sorted(self.pairs.items()):
            measurements(tables.outcomes, [name, *key], group, old.pairs[key] if old else None)
        for guest, group in sorted(self.guests.items()):
            measurements(tables.contracts, [name, guest], group,
                         old.guests[guest] if old else None)
            pair = self.files[guest]
            rust_memory, actual_memory = pair["rust"]["memory"], pair["rattle"]["memory"]
            previous = old.files[guest]["rattle"]["memory"].initial_pages if old else None
            delta = (actual_memory.initial_pages - previous
                     if actual_memory.initial_pages is not None and previous is not None else None)
            fields = zip(memory_fields(rust_memory), memory_fields(actual_memory))
            tables.memory.writerow([name, guest, *(v for values in fields for v in values),
                                     previous, delta])
            for kind in CATEGORIES:
                rust, rattle = pair["rust"].get(kind, 0), pair["rattle"].get(kind, 0)
                previous = old.files[guest]["rattle"].get(kind, 0) if old else None
                tables.sections.writerow([name, guest, kind, rust, rattle, percent(rust, rattle),
                                           previous, rattle - previous if old else ""])
        for key, group in sorted(self.groups.items()):
            measurements(tables.methods, [name, *key], group, old.groups[key] if old else None)

        for key, group in sorted(self.children.items()):
            measurements(tables.subcalls, [name, *key], group, old.children[key] if old else None,
                         DIRECT)

        for key in sorted(set(self.method_charges) | (set(old.method_charges) if old else set())):
            # Keep rows for costs completely eliminated in the candidate.
            now = self.method_charges.get(key, {})
            prior = old.method_charges.get(key, {}).get("rattle_cpu", 0) if old else None
            cpu = now.get("rattle_cpu", 0)
            tables.method_charges.writerow([
                name, *key, self.calls_by_path[key[:-2]].calls,
                *(now.get(k, 0) for k in columns(COSTS)), cpu - now.get("rust_cpu", 0),
                now.get("rattle_memory", 0) - now.get("rust_memory", 0),
                prior, cpu - prior if old else "",
            ])
        for category in sorted(set(self.charges) | (set(old.charges) if old else set())):
            now = self.charges[category]
            previous = old.charges[category]["rattle_cpu"] if old else None
            tables.charges.writerow([name, *category, *(now[k] for k in columns(COSTS)), previous,
                                     now["rattle_cpu"] - previous if old else ""])
        for key in sorted(set(self.split_charges) | (set(old.split_charges) if old else set())):
            now = self.split_charges[key]
            previous = old.split_charges[key]["rattle_cpu"] if old else None
            tables.charges_by_outcome.writerow([
                name, *key, self.host_pairs[key[:-2]].calls, *(now[k] for k in columns(COSTS)),
                percent(now["rust_cpu"], now["rattle_cpu"]),
                percent(now["rust_memory"], now["rattle_memory"]),
                previous, now["rattle_cpu"] - previous if old else "",
            ])

    def markdown(self, old, input_summary=()):
        def margin(item):
            return item.rattle - item.rust

        def row(key, metric, previous=None):
            delta = percent(metric.rust, metric.rattle)
            prior = f"{metric.rattle - previous:+,}" if previous is not None else "—"
            return (f"| {key} | {metric.rust:,} | {metric.rattle:,} | {delta + '%' if delta else '—'} "
                    f"| {metric.lower:,} / {metric.equal:,} / {metric.higher:,} | {prior} |")

        results = self.distribution.results
        rows = [
            f"## {self.name.capitalize()}",
            "",
            f"{len(self.guests)} module pairs and {self.total.calls:,} paired calls, including "
            f"{self.outcomes.get('rejection', Group()).calls:,} rejections and "
            f"{self.outcomes.get('handled', Group()).calls:,} handled conversion failures. "
            f"{sum(g.calls for g in self.children.values()):,} nested calls are reported separately.",
            "",
            f"Across the {BUDGET_FIELDS} resource and fee fields per call, Rattle improved at least one "
            f"and increased none on **{results['lower']:,}** calls. "
            f"All fields matched on {results['equal']:,}. "
            f"{results['mixed']:,} had both increases and reductions. "
            f"{results['higher']:,} had only increases. "
            "See [trade-offs by method and execution path](tradeoffs.csv). "
            "Wasm size, host cost types and two SDK post-check counters are reported separately.",
            "",
            "| Measure | Rust | Rattle | Saved | Lower / same / higher | Change from previous Rattle |",
            "| --- | ---: | ---: | ---: | ---: | ---: |",
            row("Wasm bytes", self.sizes, old.sizes.rattle if old else None),
        ]
        for key in HEADLINE:
            rows.append(row(key, self.total.metrics[key],
                            old.total.metrics[key].rattle if old else None))
        rows += [
            "",
            f"Initial memory in pages is {initial_range(self.files, 'rust')} for Rust "
            f"and {initial_range(self.files, 'rattle')} for Rattle. "
            "Each page is 64 KiB. [Declarations](memory.csv) and measured invocation "
            "memory are separate quantities.",
            "",
            "| Direct outcome | Simulation auth | Simulation outcome | Calls | Rust simulation CPU | Rattle simulation CPU |",
            "| --- | --- | --- | ---: | ---: | ---: |",
        ]
        continued = 0
        for (direct, mode, simulated), group in sorted(self.pairs.items()):
            cpu = group.metrics["simulation_cpu"]
            rows.append(f"| {direct} | {mode} | {simulated} | {group.calls:,} | "
                        f"{cpu.rust:,} | {cpu.rattle:,} |")
            if direct == "rejection" and simulated == "success":
                continued += group.calls
        if continued:
            rows += ["", f"Direct rejections with successful simulation totaled {continued:,}. "
                     "Simulated effects for those calls describe the successful path."]
        rows += ["", "### Where to look", ""]
        if old:
            rows.extend(input_summary)
        for field in HEADLINE:
            costs = {k: g.metrics[field] for k, g in self.groups.items()}
            highest = max(costs, key=lambda k: margin(costs[k]))
            lowest = min(costs, key=lambda k: margin(costs[k]))
            if margin(costs[highest]) > 0:
                pair = costs[highest]
                rows.append(f"- Largest {field} increase by method and outcome is "
                            f"{'.'.join(highest)} with {margin(pair):+,} over {pair.lower + pair.equal + pair.higher:,} calls.")
            if field == "cpu" and margin(costs[lowest]) < 0:
                rows.append(f"- Largest CPU saving by method and outcome is "
                            f"{'.'.join(lowest)} with {-margin(costs[lowest]):,} instructions.")
        sizes = sorted(((v["rattle"]["bytes"] - v["rust"]["bytes"], k)
                        for k, v in self.files.items()), reverse=True)
        increases = [f"{guest} ({delta:+,})" for delta, guest in sizes if delta > 0]
        if increases:
            rows.append("- Largest module size increases in bytes are " + ", ".join(increases[:5]) + ".")
        for meter, label_meter in (("sdk", "SDK test host"), ("simulation", "simulation")):
            changes = sorted((v["rattle_cpu"] - v["rust_cpu"], k)
                             for (m, k), v in self.charges.items() if m == meter)
            for label, parts in [("savings", [(d, k) for d, k in changes if d < 0]),
                                 ("increases", [(d, k) for d, k in reversed(changes) if d > 0])]:
                if parts:
                    text = ", ".join(f"{k} ({d:+,})" for d, k in parts[:5])
                    rows.append(f"- Largest {label_meter} CPU {label} by cost type include {text}.")
            increases = sorted(((v["rattle_cpu"] - v["rust_cpu"], k)
                                for k, v in self.method_charges.items()
                                if k[-2] == meter and v["rattle_cpu"] > v["rust_cpu"]), reverse=True)
            if increases:
                rows.extend(["", f"### Largest {label_meter} CPU increases within a method", "",
                             "| Method | Direct | Auth | Simulated | Cost type | Calls | Extra CPU |",
                             "| --- | --- | --- | --- | --- | ---: | ---: |"])
                for delta, key in increases[:5]:
                    guest, method, direct, mode, simulated, _, category = key
                    rows.append(f"| {guest}.{method} | {direct} | {mode} | {simulated} | {category} "
                                f"| {self.calls_by_path[key[:-2]].calls:,} | {delta:+,} |")
                rows.append("")
        rows.append("")
        return rows


GUIDE = f"""## Reading the comparison

Each row compares the same workload against an optimized Rust SDK build.
The counts compare individual calls, except the size row, which compares
modules. Savings use sums across the observed sample. Negative values mean
Rattle used more. The last column compares against the previous Rattle
total, where a negative change indicates a reduction.

Keep the suites separate. Migration repeats the application workloads.
The four pace comparisons share two Rust implementations. Generated integer
cases and conversions give unusual weight to edge conditions. A sum of
per-invocation memory peaks is a sample aggregate, never a process peak.
The tables also give the largest observed value on each side.

Read [summary](summary.csv) for all resource counters by direct outcome.
[Outcome pairs](outcomes.csv) further separate simulation results and
authorization modes. Recording can discover required approvals and continue
where the direct call rejected. Enforcing counts all the supplied
approvals, including unused entries.
A handled conversion failure is a successful host invocation.
See [contracts](contracts.csv) and [methods](methods.csv) for the workloads.
[Distributions](distribution.csv) give nearest-rank percentiles of individual
observations and paired differences. A positive delta means Rattle used
more. [Cost types by method](method_charges.csv) show which operations
contribute to a change in SDK test-host or simulated CPU, even when the total falls.
The [nested calls](subcalls.csv) show signed changes by depth and callee.
Parent measurements already include their descendants. {explore.CROSSOVER_SCOPE}
A child's memory delta records only an increase in the root high-water mark. Cumulative
Wasm allocation counts growth across all VMs, including children. The [Wasm sections](sections.csv)
include section headers. The [host charges](charges.csv) attribute
CPU and cumulative memory charges by cost type for each meter, including
initialization. The SDK host checks individual ledger entry sizes **after**
snapshotting the invocation. Its profile sums to `sdk_cpu`. Use `cpu` for
the invocation itself and the SDK fee calculation. The other profile sums
to `simulation_cpu`. [Charges by outcome](charges_by_outcome.csv) split those
totals by host outcome and simulation mode and outcome. Each cost type
repeats the number of calls in its group. The pinned SDK estimates fees
in stroops for the direct invocation, excluding return-value size,
transaction-envelope costs and inclusion fees.

The [manifest](manifest.json) identifies archived source measurements and
modules. A prior run must have the same Rust modules, reference requests,
pre-call ledgers, outcomes, measurements and both sets of host costs. Both runs
must also reconcile all nine pinned SDK fee fields. See `changes.csv` for
the distribution of differences within each method. Inputs with the same
request, ledger, case, outcome and Rust measurements are compared by rank for
each metric independently. The `repeated` column counts all observations in
these non-unique groups. A change at a rank cannot identify an individual
invocation within that group.
"""


def input_files(name, files, path):
    check((path / "compiler.sha256").is_file(), f"{name}: missing compiler digest")
    paths = set(sheets(name)) | {"compiler.sha256"} | delegate_inputs(name, files)
    if (path / build_info.FILE).is_file():
        paths.add(build_info.FILE)
    for pair in files.values():
        paths.update(info["file"] for info in pair.values())
    return paths


def archive(name, path, output):
    # Report only from a fresh, verified copy. A rebuild replacing a
    # measurement during collection invalidates the snapshot.
    target = output / name
    target.mkdir()
    files = modules(name, path)
    delegate_digest(name, files, path)
    names = sorted(input_files(name, files, path))
    digests = {file: sha((path / file).read_bytes()) for file in names}
    for file in names:
        destination = target / file
        destination.parent.mkdir(exist_ok=True)
        if file == build_info.FILE:
            # Only the defined, path-free fields belong in the archive.
            receipt = (path / file).read_bytes()
            build_info.validate(json.loads(receipt))
            destination.write_bytes(receipt)
        else:
            shutil.copyfile(path / file, destination)
    return digests


def invocation_increases(suite):
    # Each call has one outcome across all resource and fee fields. Keep
    # mixed cases even when the group totals happen to favour the guest.
    return sum(suite.distribution.results[k] for k in ("mixed", "higher"))


def budget_status(budget):
    mode = "was requested" if budget["requested"] else "was not requested"
    result = "pass" if budget["would_pass"] else "fail"
    return f"Strict enforcement (--check-budget) {mode}. The selected suites would {result}."


def budget_table(budget):
    rows = [
        "## Invocation budget", "",
        budget_status(budget),
        f"A call counts once if any of the {budget['fields']} invocation, simulation or fee "
        "fields exceeded Rust, even if others fell. See [trade-offs](tradeoffs.csv).", "",
        "| Suite | Paired calls | Calls above Rust | Would pass |",
        "| --- | ---: | ---: | --- |",
    ]
    for name, entry in budget["suites"].items():
        rows.append(f"| {name} | {entry['calls']:,} | {entry['calls_above_rust']:,} | "
                    f"{'Yes' if entry['would_pass'] else 'No'} |")
    return rows


def run(root, output, names, before=None, *, check_budget=False, require_build_info=False):
    prior = None
    if before:
        prior = json.loads((before / "manifest.json").read_text())
        check(prior["format"] == FORMAT, "incompatible report format")
    reports = {}
    views = {}
    budgets = {}
    builds = {}
    prior_builds = {}
    overview = [GUIDE]
    compilers = set()
    with ExitStack() as stack:
        tables = Tables(output, stack, before is not None)
        for name in names:
            files = archive(name, root / SUITES[name], output)
            suite = Suite(name, output / name, before is not None)
            builds[name] = suite.build
            compilers.add(suite.compiler)
            check(len(compilers) == 1, "mixed or partially identified compiler builds")
            old = None
            input_summary = ()
            if before:
                check(name in prior["suites"], f"baseline lacks {name}")
                old = Suite(name, before / name, True)
                verify_archive(old, prior["suites"][name])
                check(old.compiler == prior.get("compiler_sha256"), "baseline compiler digest changed")
                suite.match(old)
                prior_builds[name] = old.build
                if check_budget and old.build and suite.build:
                    check(old.build == suite.build, f"{name}: reference build changed from baseline")
                input_summary = compare_inputs(suite, old, tables.changes, HEADLINE)
            reports[name] = {
                "files": files,
                "reference": suite.reference(),
            }
            verify_archive(suite, reports[name])
            suite.tables(tables, old)
            views[name] = explore.dataset(suite, old, CATEGORIES)
            overview.extend(suite.markdown(old, input_summary))
            n = invocation_increases(suite)
            budgets[name] = {"calls": suite.total.calls, "calls_above_rust": n, "would_pass": n == 0}
            print(f"{name}  {len(suite.guests)} module pairs  {suite.total.calls:,} calls  "
                  f"{n:,} above Rust on at least one budget field")
            del suite, old
    build = build_info.consistent(builds, required=require_build_info)
    if before:
        build_info.consistent(prior_builds)
    increases = [f"{name} ({entry['calls_above_rust']:,} of {entry['calls']:,} calls)"
                 for name, entry in budgets.items() if not entry["would_pass"]]
    budget = {"requested": check_budget, "fields": BUDGET_FIELDS,
              "would_pass": not increases, "suites": budgets}
    compiler = compilers.pop()
    label = f"Rattle command SHA-256 is `{compiler}`."
    if build:
        label += (f" The SDK builds used rustc {build['rustc']}, Cargo {build['cargo']} and "
                  f"Stellar CLI {build['stellar']}. See each suite’s `build.json` for the locked inputs.")
    else:
        label += " This older run has no reference build metadata."
    explore.write(output, views, compiler, bool(before), CATEGORIES)
    overview[:0] = ["# Paired Soroban resource comparison", "", label, "",
                    "[Explore these results offline](explore.html)", "", *budget_table(budget), ""]
    (output / "report.md").write_text("\n".join(overview))
    manifest = {"format": FORMAT, "compiler_sha256": compiler, "suites": reports,
                "invocation_budget": budget,
                "explorer_sha256": sha((output / "explore.html").read_bytes())}
    if before:
        manifest["compared_with"] = sha((before / "manifest.json").read_bytes())
    (output / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")

    # Save the complete evidence even when a workload misses the budget.
    print(budget_status(budget))
    check(not check_budget or budget["would_pass"],
          "Higher than Rust on at least one invocation field in " + ", ".join(increases)
          + f". See {output / 'tradeoffs.csv'}.")


def verify_archive(suite, manifest):
    check(suite.reference() == manifest["reference"], f"{suite.name}: reference changed")
    expected = input_files(suite.name, suite.files, suite.path)
    check(set(manifest["files"]) == expected, f"{suite.name}: incomplete file inventory")
    for filename, digest in manifest["files"].items():
        check(sha((suite.path / filename).read_bytes()) == digest, f"changed input {filename}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--suite", action="append", dest="suites", choices=SUITES)
    parser.add_argument("--before", type=Path, help="compare with an earlier report directory")
    parser.add_argument("--out", type=Path, help="new directory, default target/resources/run.*")
    parser.add_argument(
        "--check-budget", action="store_true",
        help="fail after writing reports if any invocation resource or fee exceeds Rust",
    )
    parser.add_argument("--require-build-info", action="store_true",
                        help="require reference tool and workspace identities for every current suite")
    args = parser.parse_args()
    try:
        names = args.suites or list(SUITES)
        check(len(set(names)) == len(names), "choose each suite once")
        output = args.out
        if output:
            output.mkdir(parents=True)
        else:
            parent = ROOT / "target/resources"
            parent.mkdir(parents=True, exist_ok=True)
            output = Path(tempfile.mkdtemp(prefix="run.", dir=parent))
        run(ROOT, output, names, args.before, check_budget=args.check_budget,
            require_build_info=args.require_build_info)
    except (OSError, ValueError, KeyError) as error:
        sys.exit(f"Resource comparison failed. {error}")
    print(output / "report.md")


if __name__ == "__main__":
    main()
