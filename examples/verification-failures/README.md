# Verification failures

These six contracts are valid programs. Each one breaks a rule in its
specification. Compare both build modes on the same source, without
editing the [working counter](../verified-counter/counter.rt).

## 1. Run a verified build

Check the [local requirements](../README.md#requirements) and start at the
repository root. The last command **should fail**.

```sh
cd examples/verification-failures
make build
```

[`wrong-increment.rt`](wrong-increment.rt) adds two. Line 18 promises to
return the old count plus one. The compiler shows an input that breaks
that promise.

```text
Verifying wrong-increment.rt

  ✗ increment             Verification failed

    Line 18   ensures { result == old(instance[COUNT]).unwrap_or(0) + 1 }

    Counterexample
      Initial count    0 (absent)
      Expected result  1
      Actual result    2
      Final count      2
      Writes           1

Build failed. No new Wasm written.
```

On the first call, `count` is absent and `unwrap_or(0)` supplies zero. The expected
result is one. The function returns two and writes two to storage.
A failed build leaves any previous Wasm in place.

## 2. Compile the same source without verification

Stay in `examples/verification-failures/` and run the unverified build.

```sh
make build-unverified
```

```text
Building wrong-increment.rt

  ! Verification skipped (--unverified).
  ✓ Built out/unverified/wrong-increment.wasm (325 bytes)
```

The file now exists, and it still adds two. If you have Stellar CLI,
`make inspect` displays the module's exported functions.

## Compare two counterexamples

The first report used storage values. To see a failure that depends only
on arguments, try [`wrong-total.rt`](wrong-total.rt).

```sh
make build EXAMPLE=wrong-total
```

```text
Verifying wrong-total.rt

  ✗ total                 Verification failed

    Line 13   ensures { result == price + fee }

    Counterexample
      Argument price   0
      Argument fee     1
      Expected result  1
      Actual result    0

Build failed. No new Wasm written.
```

The function returns only `price`. A fee of one is enough to expose the
missing addition. See [how to read a counterexample](../../compiler/README.md#how-to-read-a-counterexample)
for the meaning of each row.

## Choose a failure

Pass the file name without `.rt` as `EXAMPLE`. Use the same name for each
command to keep the source and inspected module in sync.

| Source | Rule violated |
| --- | --- |
| [wrong-increment](wrong-increment.rt) | `increment` adds two instead of one. This is the default. |
| [wrong-total](wrong-total.rt) | `total` leaves the fee out of its return value. |
| [extra-read](extra-read.rt) | `get` reads `bonus` outside `reads { instance[COUNT] }`. |
| [missing-modifies](missing-modifies.rt) | `save` writes `count` without declaring `modifies { instance[COUNT] }`. |
| [missing-auth](missing-auth.rt) | `reset` writes without calling `owner.require_auth()`. |
| [wrong-event](wrong-event.rt) | The `Saved` event carries zero even when the method returns a different value. |

For example, run these commands one at a time. The first fails, the second
builds the unverified Wasm and the third inspects it.

```sh
make build EXAMPLE=extra-read
make build-unverified EXAMPLE=extra-read
make inspect EXAMPLE=extra-read
```

Use `make build VERBOSE=1` for the proof input and diagnostics.
All examples here run locally.
