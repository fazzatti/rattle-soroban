# Verification failures

Each contract here compiles to Wasm and breaks a rule it declares. Try both
build modes on the same file without editing the working counter. These
examples run locally and have no deploy command.

## Try both builds

Check the [requirements](../README.md#requirements), then run these commands
one at a time from `examples/verification-failures/`.

```sh
make build              # Expected to fail verification
make build-unverified   # Compile the same file without checking its rules
make inspect            # Show the unverified Wasm interface
```

The first command checks [wrong-increment.rt](wrong-increment.rt) and exits
with an error. The second passes `--unverified` to the compiler.

```text
Building wrong-increment.rt

  ! Verification skipped (--unverified).
  ✓ Built out/unverified/wrong-increment.wasm (390 bytes)
```

The bug is still present. `make inspect` shows which functions the module
exports. It cannot tell you whether their results are correct.

If you built the compiler with `cargo build --locked` at the repository root,
you can also run it directly from this directory.

```sh
../../target/debug/rattle-soroban build wrong-increment.rt
../../target/debug/rattle-soroban build wrong-increment.rt --unverified
```

## Compare two counterexamples

A counterexample is one possible call that breaks the highlighted rule.
The default `make build` shows what happens when the counter is missing.

```text
Verifying wrong-increment.rt

  ✗ increment             Verification failed

    Line 8   ensures { result == old(count) + 1 }

    Counterexample
      Initial count    0 (absent)
      Expected result  1
      Actual result    2
      Final count      2
      Writes           1

Build failed. No new Wasm written.
```

`count` is the storage key. Since it is absent, `old(count)` is zero.
The rule requires a return value of one. The function adds two, returns
two and writes two to `count` in a single operation.

Now try `make build EXAMPLE=wrong-total`. This function takes a price and
a fee and returns just the price. It uses no storage.

```text
Verifying wrong-total.rt

  ✗ total                 Verification failed

    Line 6   ensures { result == price + fee }

    Counterexample
      Argument price   0
      Argument fee     1
      Expected result  1
      Actual result    0

Build failed. No new Wasm written.
```

Here the two argument values explain the failure. The fee adds one to the
expected total. See [how to read a counterexample](../../compiler/README.md#how-to-read-a-counterexample)
for the other fields.

## Choose a failure

Set `EXAMPLE` to the file name without `.rt`. The default is `wrong-increment`.

| Example | Why verification fails |
| --- | --- |
| [wrong-increment](wrong-increment.rt) | The function adds two while its postcondition requires one more than the old value. |
| [wrong-total](wrong-total.rt) | The return value leaves out the fee. |
| [extra-read](extra-read.rt) | The getter returns the right value but also looks up `bonus`, outside `reads { count }`. |
| [missing-modifies](missing-modifies.rt) | The function writes `count` without `modifies { count }`. Mentioning `count` in `ensures` grants no write permission. |
| [missing-auth](missing-auth.rt) | The function resets the count without calling `auth::require("owner")`. |
| [wrong-event](wrong-event.rt) | The `Saved` event always carries zero, even when the function returns a different value. |

To check the read restriction and inspect the resulting unverified Wasm,
run these commands one at a time.

```sh
make build EXAMPLE=extra-read
make build-unverified EXAMPLE=extra-read
make inspect EXAMPLE=extra-read
```

Each unverified build writes its own file under `out/unverified/`. A failed
verification leaves any previous files in place.
