#!/usr/bin/env bash
# Compare the pinned Rust guest standard library with both the verifier's
# constant evaluator and a live instance of the emitted Wasm.
set -euo pipefail
root=compiler/tests/unicode
work=$(mktemp -d "$PWD/target/unicode.XXXXXX")
trap 'rm -rf "$work"' EXIT
rustc "+${SDK_TOOLCHAIN:-1.96.0}" --edition 2021 --cfg 'feature="compiler"' -O \
  "$root/generator.rs" -o "$work/generate"
for fixture in scalars context; do
  target/debug/rattle-soroban build "$root/$fixture.rt" --unverified -o "$work/$fixture.wasm"
done
"$work/generate" compiler/src/soroban/stdlib --stream |
  node "$root/check.mjs" "$work/scalars.wasm" "$work/context.wasm"
