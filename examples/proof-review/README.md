# Review a change and reproduce a counterexample

Use the [0.4.0 compiler](../../README.md#build-locally) from this directory.
These three tiny contracts run offline. The [CLI tests](../../compiler/tests/proof_review.rs)
use these exact files. No account, network submission or key is involved.

## Keep an existing promise

[echo.rt](echo.rt) accepts every `x > 1` and promises at least `x`.
It also asks for a successful example at seven. Save a baseline in a new
directory, then check [stronger.rt](stronger.rt) against it.

```sh
session=$(mktemp -d)
rattle-soroban verify echo.rt --expand --explain --smt-dir "$session/baseline"
rattle-soroban verify stronger.rt --compare "$session/baseline/receipt.json"
```

Look for `2/2 modeled cases` and `Previous guarantees retained`.
The second program also accepts one and promises exactly `x`. It admits the
entire previous domain. Try replacing `x > 0` with `x > 2` in a copy. A
successful check of that file alone can miss the lost input `2`. Comparison
must fail. Read the [comparison limits](../../compiler/verification.md#compare-a-change)
before using this gate in CI.

## Keep a failing case

[wrong.rt](wrong.rt) intentionally promises zero at minus three. Run these
commands in the same shell. The first must exit unsuccessfully and write a
case. The second must reproduce the failure and save a Rust SDK test.

```sh
rattle-soroban verify wrong.rt --counterexample "$session/wrong.json"
rattle-soroban replay-case wrong.rt "$session/wrong.json" --host-test "$session/replay.rs"
```

Look for `Reproduced a failing model`. The generated `reproduce_counterexample`
test embeds the guest bytes and asserts the **observed** result of `-3`.
Run it as an integration test in a Rust project with `soroban-sdk` 30.1.0
and its `testutils` feature. Passing that test reproduces the mismatch.

Change the promise to `result == x` in a copy and run `verify` again.
Replaying the old case against the repaired specification must fail with a
binding error. Keep the original case with the original source. Use a new
directory on each run. [Token](../sep41/) and [vault](../vault/) cases may
also involve symbolic ledger rows or callee replies. Keep those as symbolic
replays unless a separate host fixture supplies that state.
