"""Compare candidate distributions after checking the Rust reference multiset."""

from observations import METRICS, Metric, check


def ranked(rows):
    if len(rows) == 1:
        return rows
    columns = [sorted(column) for column in zip(*rows)]
    return zip(*columns)


def compare_inputs(current, previous, table, headline):
    totals = {name: Metric() for name in headline}
    for label, buckets in sorted(current.samples.items()):
        old = previous.samples[label]
        check(buckets.keys() == old.keys(), "unmatched reference inputs")
        count = current.groups[label].calls
        repeated = sum(len(rows) for rows in buckets.values() if len(rows) > 1)
        changes = [Metric() for _ in METRICS]
        worst = [("", "", "") for _ in METRICS]
        for key, rows in sorted(buckets.items()):
            prior = old[key]
            check(len(rows) == len(prior), "unmatched reference multiplicity")
            # A row's position depends on the test scheduler. For repeated
            # observations only compare the sorted marginal distributions.
            for left, right in zip(ranked(prior), ranked(rows)):
                for i, (a, b) in enumerate(zip(left, right)):
                    if b - a > changes[i].worst_increase:
                        worst[i] = key[:3]
                    changes[i].add(a, b)
        for name, delta, witness in zip(METRICS, changes, worst):
            check(delta.lower + delta.equal + delta.higher == count, "lost observation")
            check(delta.rust == previous.groups[label].metrics[name].rattle
                  and delta.rattle == current.groups[label].metrics[name].rattle,
                  "per-input deltas disagree with aggregate")
            if name in totals:
                totals[name].combine(delta)
            table.writerow([
                current.name, *label, name, count, repeated, delta.rust, delta.rattle,
                delta.rattle - delta.rust, delta.lower, delta.equal, delta.higher,
                delta.worst_increase, *witness,
            ])
    return [
        f"- Compared with the previous Rattle run, {field} fell on {m.lower:,} samples, "
        f"held steady on {m.equal:,} and rose on {m.higher:,}. "
        f"The largest increase was {m.worst_increase:,}."
        for field, m in totals.items()
    ]
