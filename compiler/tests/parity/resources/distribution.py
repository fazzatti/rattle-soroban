"""Distribution of the costs of single calls, preserving their pairing."""

from collections import Counter, defaultdict

from observations import METRICS, SDK_CHECKED, check

RANKS = (50, 90, 95, 99, 100)


def nearest(counts):
    """Observations at the nearest rank, including negative and zero deltas."""
    n = sum(counts.values())
    check(n, "empty distribution")
    result = []
    upto = 0
    for value, count in sorted(counts.items()):
        upto += count
        while len(result) < len(RANKS) and 100 * upto >= RANKS[len(result)] * n:
            result.append(value)
    return result


class Distribution:
    def __init__(self):
        self.counts = defaultdict(Counter)
        self.patterns = Counter()
        self.results = Counter()

    def add(self, path, values):
        # Preserve which measurements move together in one invocation.
        # Marginal totals cannot reveal a win on CPU and a loss on rent
        # for the very same request. Never sum counters with unlike units.
        outcome = path[2]
        lower, higher = [], []
        for field, (rust, rattle) in zip(METRICS, values, strict=True):
            # Post-invocation validation in the SDK test harness is a
            # separate diagnostic. It must never decide a contract win.
            if field not in SDK_CHECKED:
                if rattle < rust:
                    lower.append(field)
                if rattle > rust:
                    higher.append(field)
            self.counts[outcome, field, "rust"][rust] += 1
            self.counts[outcome, field, "rattle"][rattle] += 1
            self.counts[outcome, field, "delta"][rattle - rust] += 1

        if lower:
            result = "mixed" if higher else "lower"
        else:
            result = "higher" if higher else "equal"
        self.patterns[(*path, result, " ".join(lower), " ".join(higher))] += 1
        self.results[result] += 1

    def tradeoffs(self, name, writer, paths):
        counts = Counter()
        for key, n in sorted(self.patterns.items()):
            counts[key[:5]] += n
            writer.writerow([name, *key, n])
        check(dict(counts) == {k: group.calls for k, group in paths.items()},
              f"{name}: unmatched trade-off counts")

    def report(self, name, writer, groups):
        totals = defaultdict(Counter)
        for (outcome, field, kind), counts in sorted(self.counts.items()):
            totals[field, kind].update(counts)
            n = groups[outcome].calls
            check(sum(counts.values()) == n, "incomplete outcome distribution")
            writer.writerow([name, outcome, field, kind, n, *nearest(counts)])
        for (field, kind), counts in sorted(totals.items()):
            metric = groups["all"].metrics[field]
            expected = metric.rattle - metric.rust if kind == "delta" else getattr(metric, kind)
            check(sum(k * v for k, v in counts.items()) == expected,
                  f"{name}: distribution differs from {field} total")
            writer.writerow([name, "all", field, kind, groups["all"].calls, *nearest(counts)])
