"""Build an offline view from the same reconciled observations as the CSVs."""

import csv
import json
from pathlib import Path

from observations import COSTS, FEES, METRICS, ROOT, SDK_CHECKED, SIMULATION, check, nat, sha


CROSSOVER_SCOPE = ("The marginal CPU crossover counts one upload of the selected module and "
                   "assumes companion contracts are already installed. Call CPU includes nested calls.")


def values(rust, actual, prior, lower, higher, worst):
    # Preserve large integer prices and ledger-byte totals exactly in JS.
    return [str(rust), str(actual), None if prior is None else str(prior),
            lower, higher, str(worst)]


def observation(metric, prior):
    return values(metric.rust, metric.rattle, prior.rattle if prior else None,
                  metric.lower, metric.higher, metric.worst_increase)


def single(rust, rattle, previous):
    return values(rust, rattle, previous, int(rattle < rust), int(rattle > rust),
                  max(0, rattle - rust))


def dataset(suite, previous, sections):
    """Separate each request path. Never add parent calls to their children."""
    calls, modules = [], []
    charges = {"sdk": [], "simulation": []}
    for key, group in sorted(suite.observed.items()):
        prior = previous.observed[key] if previous else None
        cells = {}
        for k in METRICS:
            now = group.metrics[k]
            old = prior.metrics[k] if prior else None
            if now.rust or now.rattle or (old and old.rattle):
                cells[k] = observation(now, old)
        calls.append([*key, group.calls, cells])

    for guest, pair in sorted(suite.files.items()):
        old = previous.files[guest]["rattle"] if previous else None
        cells = {k: single(pair["rust"].get(k, 0), pair["rattle"].get(k, 0),
                           old.get(k, 0) if old else None) for k in sections}
        modules.append([guest, "", "", "", "", 1, cells])

    # Each row covers all observations for one cost type. Counts here refer
    # to categories, never to request frequencies or individual VM samples.
    keys = set(suite.charges) | (set(previous.charges) if previous else set())
    for key in sorted(keys):
        now = suite.charges[key]
        old = previous.charges[key] if previous else None
        meter, category = key
        prefix = "charge_sdk_" if meter == "sdk" else "charge_"
        cells = {prefix + k: single(now["rust_" + k], now["rattle_" + k],
                                       old["rattle_" + k] if old is not None else None)
                 for k in COSTS if k in ("cpu", "memory")}
        charges[meter].append([category, "", "", "", "", 1, cells])
    # Index each execution path once even when dozens of cost types apply.
    # Host success can include handled conversion failures. These rows
    # therefore have a separate path inventory from the application calls.
    paths, ids = [], {}
    by_cost = {"sdk": {}, "simulation": {}}
    for key in sorted(suite.calls_by_path):
        ids[key] = len(paths)
        paths.append([*key, suite.calls_by_path[key].calls])
    detail = set(suite.method_charges) | (set(previous.method_charges) if previous else set())
    for key in sorted(detail):
        now = suite.method_charges.get(key, {})
        old = previous.method_charges.get(key, {}) if previous else None
        row = [ids[key[:-2]]]
        for field in ("cpu", "memory"):
            column = "rattle_" + field
            row.extend([str(now.get("rust_" + field, 0)), str(now.get(column, 0)),
                        None if old is None else str(old.get(column, 0))])
        by_cost[key[-2]].setdefault(key[-1], []).append(row)
    return {"calls": calls, "modules": modules, "charges": charges,
            "paths": paths, "by_cost": by_cost}


def write(directory, suites, compiler, previous, sections):
    groups = {"Invocation": ROOT, "Simulation": SIMULATION, "Estimated fee": FEES,
              "Wasm": sections,
              "SDK after checks": SDK_CHECKED + ["charge_sdk_cpu", "charge_sdk_memory"],
              "Simulated host": ["charge_cpu", "charge_memory"]}
    render(directory, {"compiler": compiler, "previous": previous, "suites": suites,
                       "groups": groups})


def render(directory, data):
    payload = json.dumps(data, separators=(",", ":"), ensure_ascii=True)
    payload = payload.replace("<", r"\u003c").replace(">", r"\u003e").replace("&", r"\u0026")
    template = Path(__file__).with_name("explore.html").read_text(encoding="utf-8")
    (directory / "explore.html").write_text(template.replace("<!--REPORT-->", payload),
                                           encoding="utf-8")


def cpu_interval(upload_delta, call_delta, samples):
    """Solve samples * upload_delta + count * call_delta <= 0 for whole counts."""
    if samples == 0:
        return "unmeasured", None, None
    fixed = samples * upload_delta
    if call_delta < 0:
        if fixed > 0:
            return "from", str((fixed - 1) // -call_delta + 1), None
        return "always", "0", None
    if fixed > 0:
        return "never", None, None
    if call_delta > 0:
        return "through", "0", str(-fixed // call_delta)
    return "equal" if fixed == 0 else "always", "0", None


def projections(view):
    """Project one module's upload plus root calls, with all companions already installed."""
    sample = {row[0]: [0, 0, 0] for row in view["modules"]}
    for guest, *_, count, cells in view["calls"]:
        check(guest in sample and type(count) is int and count > 0, "unmatched call sample")
        calls = sample[guest]
        calls[0] += count
        pair = cells.get("simulation_cpu", ["0", "0"])
        calls[1] += nat(pair[0])
        calls[2] += nat(pair[1])
    output = {}
    for guest, *_, cells in view["modules"]:
        count, rust, rattle = sample[guest]
        a, b = cells["upload_simulation_cpu"][:2]
        relation, start, end = cpu_interval(nat(b) - nat(a), rattle - rust, count)
        output[guest] = {
            "samples": str(count), "rust_upload_cpu": a, "rattle_upload_cpu": b,
            "rust_sample_cpu": str(rust), "rattle_sample_cpu": str(rattle),
            "at_or_below_rust": relation, "first_count": start, "last_count": end,
        }
    return output


def write_projections(directory, suites):
    with (directory / "cpu-crossover.csv").open("x", encoding="utf-8", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["suite", "guest", "samples", "rust_upload_cpu", "rattle_upload_cpu",
                         "rust_sample_cpu", "rattle_sample_cpu", "at_or_below_rust",
                         "first_count", "last_count"])
        for suite, view in suites.items():
            view["projection"] = projections(view)
            for guest, row in view["projection"].items():
                writer.writerow([suite, guest, *row.values()])


def include_uploads(source, directory, binding, current, prior, groups):
    """Combine two matching reports without executing or copying archived scripts."""
    manifest = json.loads((source / "manifest.json").read_bytes())
    if "explorer_sha256" not in manifest or manifest.get("compared_with") != binding.get("previous"):
        # Standalone installation comparisons (including older format 5
        # archives) can use a different baseline from the call report.
        return False
    raw = (source / "explore.html").read_bytes()
    check(sha(raw) == manifest["explorer_sha256"], "changed call explorer")
    marker = b'<script type="application/json" id="results">'
    check(raw.count(marker) == 1, "missing or repeated explorer data")
    data = json.loads(raw.partition(marker)[2].partition(b"</script>")[0])
    check(data["compiler"] == manifest["compiler_sha256"] and
          data["previous"] == bool(prior), "different explorer builds")
    data["installation"] = {key: ["upload_" + field for field in fields]
                            for key, fields in groups.items()}
    seen = set()
    for suite, view in data["suites"].items():
        for row in view["modules"]:
            rust, guest = (suite, row[0], "rust"), (suite, row[0], "rattle")
            check(rust not in seen, "repeated installation")
            seen.update((rust, guest))
            cells = row[-1]
            check(cells["bytes"][:3] == [str(current[rust]["wasm_bytes"]),
                                         str(current[guest]["wasm_bytes"]),
                                         str(prior[guest]["wasm_bytes"]) if prior else None],
                  "different upload sizes")
            for fields in groups.values():
                for key in fields:
                    cells["upload_" + key] = single(current[rust][key], current[guest][key],
                                                    prior[guest][key] if prior else None)
    check(seen == current.keys(), "different installation population")
    write_projections(directory, data["suites"])
    render(directory, data)
    return True
