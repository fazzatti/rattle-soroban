"""Measure initial Wasm installation in a local Soroban host, never over RPC."""

import argparse
import csv
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import build_info
import explore
from observations import FORMAT, SIDES, SUITES, check, modules, nat, sha, table

ROOT = Path(__file__).resolve().parents[4]

FIELDS = """
wasm_bytes simulation_cpu simulation_memory simulation_wasm_alloc_bytes
simulation_read_only_entries simulation_read_write_entries simulation_restored_entries
simulation_disk_read_bytes simulation_write_bytes simulation_output_bytes simulation_auth_entries
simulation_events simulation_ttl_changes simulation_code_rent_entries simulation_code_rent_bytes
simulation_code_rent_ledger_bytes code_xdr_bytes code_vm_bytes ledger_sequence live_until_ledger
lifetime_ledgers n_instructions n_functions n_globals n_table_entries n_types n_data_segments
n_elem_segments n_imports n_exports n_data_segment_bytes
""".split()
CONTEXT = {"ledger_sequence", "live_until_ledger", "lifetime_ledgers"}
LABELS = ["suite", "guest", "side"]

# soroban-env-host 30.0.1 budget.rs, budget/model.rs and vm/parsed_module.rs.
# Each ParseWasm charge rounds independently at 7 binary fractional bits.
# Cross-check the total reported by the actual VM, isolating each term for
# comparing two code entries with very different parsed shapes.
WEIGHTS = {
    "n_instructions": 6457,
    "n_functions": 47464,
    "n_globals": 13420,
    "n_table_entries": 6285,
    "n_types": 64670,
    "n_data_segments": 29074,
    "n_elem_segments": 48095,
    "n_imports": 103229,
    "n_exports": 36394,
    "n_data_segment_bytes": 257,
}
HIGHLIGHTS = {
    "wasm_bytes": "Wasm bytes",
    "simulation_cpu": "Upload CPU",
    "simulation_memory": "Sum of upload peaks (bytes)",
    "code_xdr_bytes": "Encoded code (bytes)",
    "code_vm_bytes": "Parsed module (bytes)",
    "simulation_code_rent_bytes": "Code rent size (bytes)",
    "simulation_code_rent_ledger_bytes": "Initial rent (ledger-bytes)",
}


EXPLORE = {
    "First upload": [k for k in FIELDS if k.startswith("simulation_") and "_rent_" not in k],
    "Code rent": ["wasm_bytes", "code_xdr_bytes", "code_vm_bytes",
                  "simulation_code_rent_entries", "simulation_code_rent_bytes",
                  "simulation_code_rent_ledger_bytes"],
    "Parsed cost in bytes": ["vm_base", *("vm_" + k[2:] for k in WEIGHTS)],
    "Wasm counts": list(WEIGHTS),
}


def workload(archive):
    """Only pass verified archive modules to the local upload simulation."""
    raw = (archive / "manifest.json").read_bytes()
    manifest = json.loads(raw)
    check(manifest["format"] == FORMAT, "incompatible report format")
    check(re.fullmatch("[a-f0-9]{64}", manifest["compiler_sha256"]), "invalid compiler")
    suites = manifest["suites"]
    check(suites and suites.keys() <= SUITES.keys(), "unknown or empty report suites")
    result = {}
    builds = {}
    for suite, report in sorted(suites.items()):
        directory = archive / suite
        files = report["files"]
        receipt = directory / build_info.FILE
        if build_info.FILE in files or receipt.exists():
            check(sha(receipt.read_bytes()) == files.get(build_info.FILE),
                  f"{suite}: changed reference build metadata")
            builds[suite] = build_info.read(receipt)
        else:
            builds[suite] = None
        for name in ("sizes.csv", "sha256.txt", "compiler.sha256"):
            check(sha((directory / name).read_bytes()) == files[name], f"{suite}: changed {name}")
        check((directory / "compiler.sha256").read_text().strip() == manifest["compiler_sha256"],
              f"{suite}: changed compiler")
        for guest, pair in modules(suite, directory).items():
            for side in SIDES:
                member = pair[side]
                file = member["file"]
                check(files[file] == member["digest"], f"{suite}: changed {file}")
                if side == "rust":
                    check(report["reference"]["modules"][guest] == files[file],
                          f"{suite}: changed reference {guest}")
                path = (directory / file).resolve()
                check(path.is_relative_to(directory.resolve()), f"{suite}: unexpected {file}")
                check(not set(str(path)).intersection("\r\n\t"), "invalid module path")
                result[suite, guest, side] = path, files[file], member["bytes"]
    build_info.consistent(builds)
    return sha(raw), result


def sizes(row):
    parts = {"vm_base": 17564}
    for key, weight in WEIGHTS.items():
        parts["vm_" + key[2:]] = (row[key] * weight) >> 7
    check(row["code_vm_bytes"] == sum(parts.values()), "parsed module cost mismatch")
    xdr = row["code_xdr_bytes"]
    check(xdr >= row["wasm_bytes"] and xdr == row["simulation_write_bytes"],
          "uploaded entry size mismatch")
    charged = row["simulation_code_rent_bytes"]
    check(charged == xdr + row["code_vm_bytes"], "code rent size mismatch")
    check((row["ledger_sequence"], row["live_until_ledger"], row["lifetime_ledgers"])
          == (100, 4195, 4096), "unexpected first upload lifetime")
    check(row["simulation_code_rent_ledger_bytes"] == charged * row["lifetime_ledgers"],
          "code rent duration mismatch")
    for kind in ("read_write_entries", "ttl_changes", "code_rent_entries"):
        check(row["simulation_" + kind] == 1, f"unexpected {kind}")
    for kind in ("read_only_entries", "disk_read_bytes", "restored_entries",
                 "auth_entries", "events"):
        check(row["simulation_" + kind] == 0, f"unexpected {kind}")
    return parts


def read(source, expected):
    seen, grouped = {}, {}
    for row in table(source, LABELS + ["sha256"] + FIELDS):
        key = tuple(row[k] for k in LABELS)
        check(key in expected and key not in seen, f"unexpected or repeated upload {key}")
        _, digest, size = expected[key]
        values = {name: nat(row[name]) for name in FIELDS}
        check(row["sha256"] == digest and values["wasm_bytes"] == size, f"changed module {key}")
        values.update(sizes(values))
        if digest in grouped:
            check(values == grouped[digest], f"identical modules produced different costs at {key}")
        grouped[digest] = values
        seen[key] = values
    check(seen.keys() == expected.keys(), "incomplete upload observations")
    return seen


def record(selection, to):
    # Paths stay in the temporary inventory and never enter the report.
    with tempfile.TemporaryDirectory() as temp:
        request = Path(temp) / "inventory.tsv"
        request.write_text("".join("\t".join([*key, str(path)]) + "\n"
                                   for key, (path, _, _) in sorted(selection.items())))
        env = dict(os.environ, RATTLE_UPLOAD_INPUT=str(request.resolve()),
                   RATTLE_UPLOAD_OUTPUT=str(to.resolve()), CARGO_TARGET_DIR=str(ROOT / "target/host"))
        toolchain = env.get("SDK_TOOLCHAIN", "1.96.0")
        subprocess.run(["cargo", "+" + toolchain, "test", "--locked", "--manifest-path",
                        "compiler/tests/host/Cargo.toml", "--features", "parity",
                        "--test", "upload"], env=env, cwd=ROOT, check=True)
    return read(to, selection)


def display(number):
    return "" if number is None else f"{number:+,}"


def compare(output, current, baseline):
    intro = [
        "# First installation in a local Soroban host", "",
        "Each module starts with its own empty ledger at sequence 100. The host records",
        "one upload and a 4,096-ledger lifetime. This simulation creates no instances",
        "and sends no transactions. Invocation costs and estimated fees are separate.", "",
        "Read [individual modules](modules.csv) for the raw changes, declared cost inputs",
        "and computed contributions to parsed memory. The [totals](summary.csv) stay",
        "separate by suite. A negative delta favors the current Rattle module. Each",
        "prior delta measures a change from the earlier Rattle build on the same host.", "",
    ]
    totals = {}
    with (output / "modules.csv").open("x", newline="") as stream:
        w = csv.writer(stream, lineterminator="\n")
        w.writerow(["suite", "guest", "metric", "rust", "rattle", "delta",
                    "previous_rattle", "change"])
        for suite, guest, side in sorted(current):
            if side != "rust":
                continue
            rust, actual = (current[suite, guest, s] for s in SIDES)
            previous = baseline[suite, guest, "rattle"] if baseline else {}
            if baseline:
                check(baseline[suite, guest, "rust"] == rust, f"{suite}.{guest}: changed Rust cost")
            groups = totals.setdefault(suite, {})
            for metric, reference in rust.items():
                if metric in CONTEXT:
                    continue
                value = actual[metric]
                old = previous.get(metric)
                w.writerow([suite, guest, metric, reference, value, value - reference, old,
                            value - old if baseline else ""])
                groups.setdefault(metric, []).append((reference, value, old, guest))
    with (output / "summary.csv").open("x", newline="") as stream:
        w = csv.writer(stream, lineterminator="\n")
        w.writerow(["suite", "metric", "pairs", "rust", "rattle", "delta", "lower", "equal",
                    "higher", "previous_rattle", "change"])
        for suite, groups in totals.items():
            intro += [f"## {suite}", "",
                      "| Measure | Rust | Rattle | Delta | Lower / same / higher | Prior delta |",
                      "| --- | ---: | ---: | ---: | ---: | ---: |"]
            for metric, samples in groups.items():
                reference, actual, previous, _ = zip(*samples)
                r, t = sum(reference), sum(actual)
                old = sum(previous) if baseline else None
                change = t - old if baseline else None
                delta = [b - a for a, b in zip(reference, actual)]
                counts = sum(n < 0 for n in delta), delta.count(0), sum(n > 0 for n in delta)
                w.writerow([suite, metric, len(samples), r, t, t - r, *counts, old, change])
                if metric in HIGHLIGHTS:
                    freq = " / ".join(map(str, counts))
                    intro.append(f"| {HIGHLIGHTS[metric]} | {r:,} | {t:,} | {t-r:+,} | "
                                 f"{freq} | {display(change)} |")
            intro.append("")
            rents = groups["simulation_code_rent_bytes"]
            largest = sorted(((b - a, guest) for a, b, _, guest in rents if b > a), reverse=True)
            if largest:
                names = ", ".join(f"{g} (+{delta:,})" for delta, g in largest[:5])
                intro.extend([f"Highest excess code rent sizes in bytes include {names}.", ""])
    (output / "report.md").write_text("\n".join(intro))


def run(source, output, before=None):
    digest, files = workload(source)
    manifest = {"source": digest}
    baseline = None
    if before:
        old_digest, old = workload(before)
        manifest["previous"] = old_digest
        check(old.keys() == files.keys(), "changed module population")
        for key in files:
            if key[-1] == "rust":
                check(files[key][1:] == old[key][1:], f"{key}: changed Rust module")
        baseline = record(old, output / "previous.csv")
    current = record(files, output / "uploads.csv")
    compare(output, current, baseline)
    if explore.include_uploads(source, output, manifest, current, baseline, EXPLORE):
        with (output / "report.md").open("a") as guide:
            guide.write("\n[Explore first uploads and calls offline](explore.html)\n\n"
                        f"{explore.CROSSOVER_SCOPE} The [CPU crossover table](cpu-crossover.csv) "
                        "uses mean simulated CPU per call for each contract. First and last counts "
                        "are inclusive. The range describes when Rattle uses at most as much CPU "
                        "as Rust. Prices, rent and memory remain separate.\n")
    manifest["files"] = {p.name: sha(p.read_bytes()) for p in sorted(output.iterdir())}
    (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="completed resource report")
    parser.add_argument("--before", type=Path, help="earlier report with the same Rust modules")
    parser.add_argument("--out", type=Path, required=True, help="new directory for results")
    args = parser.parse_args()
    try:
        args.out.mkdir(parents=True)
        run(args.source, args.out, args.before)
        print(args.out / "report.md")
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        sys.exit(f"Local installation measurement failed. {error}")
