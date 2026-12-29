"""Read paired Soroban observations. Every row must reconcile before reporting."""

import csv
import hashlib
import re
from collections import Counter, defaultdict
from dataclasses import dataclass, field

from wasm_memory import read as memory_declaration


FORMAT = 5
SUITES = {
    "parity": "target/parity",
    "migration": "target/parity/migrated",
    "stellar": "target/stellar/latest",
    "pace": "examples/pace/out",
    "integers": "target/integer-methods",
    "conversions": "target/conversion-methods",
}
DIRECT = """
cpu memory memory_reads disk_reads writes write_bytes event_bytes disk_read_bytes
persistent_rent_ledger_bytes persistent_entry_rent_bumps
temporary_rent_ledger_bytes temporary_entry_rent_bumps
""".split()
RENT = [f"simulation_{kind}_rent_{unit}"
        for kind in ("code", "persistent", "temporary")
        for unit in ("entries", "bytes", "ledger_bytes")]
SIMULATION = ["simulation_" + name for name in """
cpu memory wasm_alloc_bytes read_only_entries read_write_entries restored_entries disk_read_bytes
write_bytes output_bytes auth_entries events ttl_changes
""".split()] + RENT
FEES = ["fee_" + name for name in """
total instructions disk_read_entries write_entries disk_read_bytes write_bytes
contract_events persistent_entry_rent temporary_entry_rent
""".split()]
# Only the 12 native invocation counters have signed subcall deltas.
ROOT = DIRECT + ["wasm_alloc_bytes"]
SDK_CHECKED = ["sdk_cpu", "sdk_memory"]
METRICS = ROOT + SIMULATION + FEES + SDK_CHECKED
COSTS = ["cpu", "memory", "iterations", "inputs"]
SIDES = ("rust", "rattle")


def check(test, message):
    if not test:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def table(path, columns, *, allow_empty=False):
    with path.open(encoding="utf-8", newline="") as handle:
        reader = csv.DictReader(handle)
        names = reader.fieldnames or []
        check(sorted(names) == sorted(columns), f"{path}: unexpected columns {names}")
        count = 0
        for row in reader:
            count += 1
            check(None not in row and all(row.values()), f"{path}:{count + 1}: incomplete row")
            yield row
        check(count or allow_empty, f"{path}: empty report")


def nat(number):
    check(number.isascii() and number.isdecimal(), f"invalid resource quantity {number!r}")
    return int(number)


def columns(names):
    return [f"{side}_{name}" for name in names for side in SIDES]


def flag(text):
    check(text in ("true", "false"), f"invalid outcome {text!r}")
    return text == "true"


def outcome(text):
    return "success" if flag(text) else "rejection"


def simulation(row):
    mode = row["auth_mode"]
    check(mode in ("recording", "enforcing"), f"invalid auth mode {mode!r}")
    return mode, outcome(row["simulation_success"])


def host_outcome(direct):
    # A handled conversion failure is an ordinary successful host invocation.
    return "success" if direct == "handled" else direct


def sheets(name):
    call = name if name in ("integers", "conversions") else "invocations"
    paths = [f"{call}.csv", "sizes.csv", "costs.csv", "sha256.txt"]
    return paths + ["subcalls.csv"] if call == "invocations" else paths


def module_paths(name, guest):
    check(re.fullmatch("[a-zA-Z0-9_-]+", guest), f"unexpected module name {guest!r}")
    if name == "pace":
        return (guest.removeprefix("port-") + ".wasm",
                guest + ".wasm" if guest.startswith("port-") else "pace.wasm")
    return f"rust/reference_{guest}.wasm", f"rattle/{guest}.wasm"


def leb(data, cursor):
    value = 0
    for shift in range(0, 35, 7):
        check(cursor < len(data), "truncated Wasm integer")
        byte = data[cursor]
        cursor += 1
        value |= (byte & 127) << shift
        if byte < 128:
            check(value <= 0xFFFFFFFF, "overflow in Wasm integer")
            return value, cursor
    raise ValueError("invalid Wasm section size")


def layout(data):
    # The compiler and host have already validated the module. Include each
    # section's ID and length prefix so the buckets sum to the file length.
    check(data[:8] == b"\0asm\x01\0\0\0", "expected a Wasm 1 module")
    total = Counter(other=8)
    pos = 8
    while pos < len(data):
        tag = data[pos]
        length, start = leb(data, pos + 1)
        end = start + length
        check(end <= len(data), "truncated Wasm section")
        kind = {0: "custom", 2: "imports", 10: "code", 11: "data"}.get(tag, "other")
        total[kind] += end - pos
        pos = end
    return total


def modules(name, path):
    expected = {}
    for line in (path / "sha256.txt").read_text().splitlines():
        digest, key = line.split()
        check(re.fullmatch("[0-9a-f]{64}", digest) and key not in expected, line)
        expected[key] = digest
    seen = set()
    result = {}
    for row in table(path / "sizes.csv", ["guest"] + columns(["bytes"])):
        guest = row["guest"]
        check(guest not in result, f"{name}: duplicate module {guest}")
        paths = module_paths(name, guest)
        if paths[0] not in expected and name in ("parity", "migration"):
            paths = (f"rust/example_{guest}.wasm", f"rattle/example_{guest}.wasm")
        detail = {}
        for side, key in zip(SIDES, paths):
            check(key in expected, f"{name}: missing {key}")
            data = (path / key).read_bytes()
            check(sha(data) == expected[key], f"{name}: digest mismatch for {key}")
            check(len(data) == nat(row[side + "_bytes"]), f"{name}: size mismatch for {key}")
            seen.add(key)
            detail[side] = dict(file=key, digest=expected[key], bytes=len(data),
                                memory=memory_declaration(data), **layout(data))
        result[guest] = detail
    check(seen == set(expected), f"{name}: unmeasured modules {set(expected) - seen}")
    return result


@dataclass
class Metric:
    rust: int = 0
    rattle: int = 0
    lower: int = 0
    equal: int = 0
    higher: int = 0
    rust_peak: int = 0
    rattle_peak: int = 0
    worst_increase: int = 0

    def add(self, rust, rattle):
        self.rust += rust
        self.rattle += rattle
        if not self.lower + self.equal + self.higher:
            self.rust_peak, self.rattle_peak = rust, rattle
        self.lower += rattle < rust
        self.equal += rattle == rust
        self.higher += rattle > rust
        self.rust_peak = max(self.rust_peak, rust)
        self.rattle_peak = max(self.rattle_peak, rattle)
        self.worst_increase = max(self.worst_increase, rattle - rust)

    def combine(self, other):
        self.rust += other.rust
        self.rattle += other.rattle
        self.lower += other.lower
        self.equal += other.equal
        self.higher += other.higher
        self.rust_peak = max(self.rust_peak, other.rust_peak)
        self.rattle_peak = max(self.rattle_peak, other.rattle_peak)
        self.worst_increase = max(self.worst_increase, other.worst_increase)


@dataclass
class Group:
    calls: int = 0
    metrics: dict = field(default_factory=lambda: defaultdict(Metric))

    def add(self, row):
        self.calls += 1
        pairs = {}
        for name in METRICS:
            rust, rattle = nat(row["rust_" + name]), nat(row["rattle_" + name])
            self.metrics[name].add(rust, rattle)
            pairs[name] = (rust, rattle)
        for i, side in enumerate(SIDES):
            for name in ("cpu", "memory"):
                check(pairs["sdk_" + name][i] >= pairs[name][i],
                      f"{side}: end-of-call SDK {name} below the invocation meter")
            total = sum(pairs[k][i] for k in FEES[1:])
            check(pairs["fee_total"][i] == total, f"{side}: fee components do not add up")
            for entries, size, charge in zip(RENT[::3], RENT[1::3], RENT[2::3]):
                if pairs[entries][i] == 0:
                    check(pairs[size][i] == pairs[charge][i] == 0,
                          f"{side}: simulation rent without a change in {entries}")
                else:
                    check(pairs[size][i] >= pairs[entries][i],
                          f"{side}: missing size for {entries}")
        return list(pairs.values())

    def combine(self, other):
        self.calls += other.calls
        for name, metric in other.metrics.items():
            self.metrics[name].combine(metric)


def invocation_keys(name):
    header = {
        "integers": ["type", "method", "case", "success"],
        "conversions": ["guest", "method", "source", "dest", "case", "converted"],
    }.get(name, ["guest", "method", "success"])
    return header + ["request_sha256", "ledger_sha256", "auth_mode", "simulation_success"]


def calls(name, path, samples=None, distribution=None):
    groups = defaultdict(Group)
    reference = []
    parents = []
    cases = set()
    identity_columns = invocation_keys(name)
    committed = columns(["simulation_write_bytes", "simulation_events",
                         "simulation_output_bytes", "simulation_ttl_changes"] + RENT)
    for row in table(path / sheets(name)[0], identity_columns + columns(METRICS)):
        guest = "int_" + row["type"] if name == "integers" else row["guest"]
        method = row["method"]
        channel = outcome(row.get("success", "true"))
        if name == "conversions" and not flag(row["converted"]):
            channel = "handled"
        mode, simulated = simulation(row)
        if simulated == "rejection":
            check(channel == "rejection",
                  f"{name} {guest}.{method}: direct success requires simulation success")
            # Recording mode reports a footprint even on an error, but
            # the host only externalizes changes and output on success.
            check(not any(nat(row[c]) for c in committed),
                  f"{name} {guest}.{method}: failed simulation has output or ledger changes")
        request = row["request_sha256"]
        check(re.fullmatch("[0-9a-f]{64}", request), f"{name}: invalid request digest")
        ledger = row["ledger_sha256"]
        check(re.fullmatch("[0-9a-f]{64}", ledger), f"{name}: invalid ledger digest")
        if "case" in row:
            key = guest, method, nat(row["case"])
            check(key not in cases, f"{name}: duplicate case {key}")
            cases.add(key)
        label = guest, method, channel
        values = groups[guest, method, channel, mode, simulated].add(row)
        if distribution is not None:
            distribution.add((guest, method, channel, mode, simulated), values)
        # Repeated calls can land on different state. Fingerprint a multiset
        # of request, outcome, case columns and the complete Rust observation.
        identity = [row[k] for k in identity_columns] + [a for a, _ in values]
        reference.append(hashlib.sha256(repr(identity).encode()).digest())
        if samples is not None:
            key = (request, ledger, row.get("case", ""), reference[-1])
            samples.setdefault(label, {}).setdefault(key, []).append(tuple(b for _, b in values))
        if "case" not in row:
            # The nested file names the root by direct outcome and original
            # request. Its paired reference digest binds both outcomes.
            parents.append(([guest, method, row["success"], request], reference[-1]))
    return groups, sha(b"".join(sorted(reference))), parents


def profile(path, groups):
    expected = aggregate(groups, lambda guest, method, direct, mode, simulated:
                         (guest, method, host_outcome(direct), mode, simulated))
    digest = []
    charged = defaultdict(Counter)
    costs = defaultdict(Counter)
    split = defaultdict(Counter)
    methods = {}
    seen = set()
    keys = ["guest", "method", "success", "auth_mode", "simulation_success", "meter", "cost_type", "calls"]
    for row in table(path / "costs.csv", keys + columns(COSTS)):
        group = (outcome(row["success"]), *simulation(row))
        meter = row["meter"]
        check(meter in ("sdk", "simulation"), f"invalid meter {meter!r}")
        key, category = (row["guest"], row["method"], *group), (meter, row["cost_type"])
        check(key in expected, f"unknown profile group {key}")
        check(nat(row["rust_iterations"]) or nat(row["rattle_iterations"]),
              f"{key}: empty tracker {category}")
        check(nat(row["calls"]) == expected[key].calls, f"{key}: wrong number of calls")
        check((key, category) not in seen, f"{key}: duplicate {category}")
        seen.add((key, category))
        methods[(*key, *category)] = Counter({k: nat(row[k]) for k in columns(COSTS)})
        for side in SIDES:
            charged[key, meter][side] += nat(row[side + "_cpu"])
            charged[key, meter][side + "_memory"] += nat(row[side + "_memory"])
            if nat(row[side + "_iterations"]) == 0:
                check(not any(nat(row[side + "_" + k]) for k in COSTS),
                      f"{key}: {side} charge without iterations for {category}")
            for unit in COSTS:
                column = side + "_" + unit
                value = nat(row[column])
                costs[category][column] += value
                split[(*group, *category)][column] += value
        # A tracker used only by Rattle can appear or disappear without
        # changing the reference. Keep it in the comparison table.
        if nat(row["rust_iterations"]):
            digest.append(repr([row[x] for x in keys + ["rust_" + x for x in COSTS]]))
    for key, group in expected.items():
        for meter in ("sdk", "simulation"):
            prefix = meter + "_"
            for side in SIDES:
                cpu = getattr(group.metrics[prefix + "cpu"], side)
                check(cpu == charged[key, meter][side], f"{key}: {side} {meter} CPU profile mismatch")
                peak_sum = getattr(group.metrics[prefix + "memory"], side)
                check(charged[key, meter][side + "_memory"] >= peak_sum,
                      f"{key}: {side} {meter} memory charges below sum of peaks")
    return costs, split, methods, sha("\n".join(sorted(digest)).encode())


def aggregate(groups, index):
    result = defaultdict(Group)
    for key, group in groups.items():
        result[index(*key)].combine(group)
    return result
