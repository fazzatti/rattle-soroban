"""Attribute nested host deltas without adding them to top-level costs."""

import hashlib
import re
from collections import defaultdict

from observations import DIRECT, SIDES, Group, check, columns, nat, sha, table


def signed(value):
    # SubInvocationResources reports signed net changes. A child can
    # remove a write or shorten a value already present in the footprint.
    check(re.fullmatch(r"0|-?[1-9][0-9]*", value), f"invalid resource delta {value!r}")
    return int(value)


def children(path, parents):
    keys = ["guest", "method", "success", "request_sha256"]
    header = keys + ["invocation", "path", "callee"] + columns(DIRECT)
    seen = set()
    widths = defaultdict(int)
    reference = []
    groups = defaultdict(Group)
    for row in table(path / "subcalls.csv", header, allow_empty=True):
        root = nat(row["invocation"])
        check(0 < root <= len(parents), f"subcall has unknown root {root}")
        identity, digest = parents[root - 1]
        check([row[k] for k in keys] == identity, f"subcall disagrees with root {root}")
        branch = tuple(nat(component) for component in row["path"].split("."))
        check(".".join(map(str, branch)) == row["path"], "noncanonical child index")
        check((root, branch) not in seen, f"duplicate subcall {root}/{branch}")
        seen.add((root, branch))
        widths[root, branch[:-1]] += 1
        # Charge attribution includes the complete subtree. Never roll
        # across depths or include these amounts in the root aggregate.
        callee = row["callee"]
        check(re.fullmatch(r"(?:[A-Za-z0-9._()-]|%[0-9A-Fa-f]{2})+", callee),
              "malformed callee identity")
        channel = "success" if row["success"] == "true" else "rejection"
        group = groups[row["guest"], row["method"], channel, len(branch), callee]
        group.calls += 1
        values = []
        for name in DIRECT:
            rust, rattle = [signed(row[s + "_" + name]) for s in SIDES]
            group.metrics[name].add(rust, rattle)
            values.append(rust)
        reference.append(hashlib.sha256(digest + repr((branch, callee, values)).encode()).digest())

    for root, branch in seen:
        check(len(branch) == 1 or (root, branch[:-1]) in seen, "subcall has no parent")
        check(branch[-1] < widths[root, branch[:-1]], "subcall indices have gaps")
    return groups, sha(b"".join(sorted(reference)))
