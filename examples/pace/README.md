# Five laps and a personal best

A runner records five lap times in milliseconds. The result is the
**middle time** when sorted. One slow lap and one unusually fast lap
cannot set a record on their own. Every value must be positive when
saving a result. Ties leave the previous record in place.

| Call | Result | Side effects |
| --- | --- | --- |
| `middle(58000, 60000, 57000, 92000, 61000)` | `60000` | None. This calculation also accepts zero. |
| `record(runner, 58000, 60000, 57000, 92000, 61000)` | `60000` on the first authorized submission | Writes a persistent `u32` under the runner’s address and emits `best` with the runner as a topic and `60000` as data. |
| `record` with one zero | Contract error 1 | The previous entry survives. |
| `record` with a median of `60000` or higher | Contract error 2 | The previous entry survives. |
| `best(runner)` | `Some(60000)`, or `None` for another runner with no record | Public read. |

## Build and verify

Run these commands from this directory with the
[standalone compiler](../../README.md#quick-start) on your `PATH`.

```sh
work=$(mktemp -d)
rattle-soroban build pace.rt --smt-dir "$work/pace" -o "$work/pace.wasm"
rattle-soroban verify "$work/pace/spec.json" "$work/pace.wasm"
```

## Why the median is well defined

The [rules](pace.rt) require at least three inputs on each side of the
answer, counting equality on both sides. This identifies the median even
when all five times match. The other rules check authorization, the storage
key, strict improvement, zero rejection and the event. A signature identifies
the runner. The verifier cannot tell whether a lap was timed correctly.

A separate [instruction-level proof](../../compiler/tests/compiler_proofs/pace.rs)
checks the three exports with symbolic inputs, malformed words and failures
at host calls.
